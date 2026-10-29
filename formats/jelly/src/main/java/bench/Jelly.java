package bench;

import java.io.BufferedOutputStream;
import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Locale;
import java.util.function.Supplier;

import eu.neverblink.jelly.convert.jena.JenaConverterFactory;
import eu.neverblink.jelly.convert.jena.riot.JellyFormatVariant;
import eu.neverblink.jelly.convert.jena.riot.JellyLanguage;
import eu.neverblink.jelly.convert.jena.riot.JellyStreamWriter;
import eu.neverblink.jelly.core.JellyOptions;
import eu.neverblink.jelly.core.proto.v1.LogicalStreamType;
import eu.neverblink.jelly.core.proto.v1.PhysicalStreamType;
import org.apache.jena.datatypes.xsd.XSDDatatype;
import org.apache.jena.graph.Node;
import org.apache.jena.graph.Triple;
import org.apache.jena.riot.Lang;
import org.apache.jena.riot.RDFParser;
import org.apache.jena.riot.system.StreamRDFBase;

/**
 * Jelly, written and read by its reference implementation, Jelly-JVM through Apache Jena, for
 * the formats suite (`../src/jelly.rs` runs it):
 *
 * <pre>java -jar target/formats-jelly.jar &lt;data.nt&gt; &lt;data.jelly&gt; &lt;runs&gt; &lt; accesses</pre>
 *
 * <p>The N-Triples are parsed into memory unmeasured, as the suite holds its triples before
 * writing every other layout, and then written as one Jelly stream of triples with the
 * {@code BIG_STRICT} preset (a name table of 4000 entries, prefixes 150, datatypes 32)
 * in the writer's default frames of 1024 rows. Reading is a full decode. Jelly is a
 * stream with no access path, so each access is a full decode that counts the triples matching
 * it. The accesses come on standard input, one per line: name, subject, predicate and object
 * (an IRI, a simple literal in quotes, or empty when unbound) and the bounds of a range of the
 * object's lexical form (empty when there is none), separated by tabs. Every time is the median
 * of {@code runs} runs after one unmeasured run, as the suite times; the answer is one JSON
 * object on standard output.
 */
public final class Jelly {
    private record Access(String name, String subject, String predicate, String object, String low, String high) {
        boolean matches(Triple t) {
            return (subject == null || t.getSubject().isURI() && t.getSubject().getURI().equals(subject))
                && (predicate == null || t.getPredicate().getURI().equals(predicate))
                && (object == null || term(t.getObject()).equals(object))
                && (low == null || t.getObject().isLiteral()
                    && t.getObject().getLiteralLexicalForm().compareTo(low) >= 0
                    && t.getObject().getLiteralLexicalForm().compareTo(high) <= 0);
        }

        /** An IRI as itself, a simple literal in quotes, as the suite writes a bound object. */
        private static String term(Node n) {
            if (n.isURI()) return n.getURI();
            if (n.isLiteral() && n.getLiteralDatatype().equals(XSDDatatype.XSDstring)) {
                return "\"" + n.getLiteralLexicalForm() + "\"";
            }
            return "";
        }
    }

    /** Counts the triples of a decoded stream that match, or every triple. */
    private static final class Counter extends StreamRDFBase {
        private final Access access;
        long count;

        Counter(Access access) {
            this.access = access;
        }

        @Override
        public void triple(Triple t) {
            if (access == null || access.matches(t)) count++;
        }
    }

    private record Timed<T>(double seconds, T last) {}

    private static <T> Timed<T> timed(int runs, Supplier<T> f) {
        T last = f.get();
        double[] times = new double[Math.max(runs, 1)];
        for (int i = 0; i < times.length; i++) {
            long start = System.nanoTime();
            last = f.get();
            times[i] = (System.nanoTime() - start) / 1e9;
        }
        Arrays.sort(times);
        return new Timed<>(times[times.length / 2], last);
    }

    private static long count(Path jelly, Access access) {
        Counter counter = new Counter(access);
        RDFParser.source(jelly).lang(JellyLanguage.JELLY).parse(counter);
        return counter.count;
    }

    private static String nullIfEmpty(String s) {
        return s.isEmpty() ? null : s;
    }

    public static void main(String[] args) throws IOException {
        if (args.length != 3) {
            throw new IllegalArgumentException("usage: <data.nt> <data.jelly> <runs> < accesses");
        }
        Path nt = Path.of(args[0]);
        Path jelly = Path.of(args[1]);
        int runs = Integer.parseInt(args[2]);
        JellyLanguage.register();

        List<Access> accesses = new ArrayList<>();
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        for (String line; (line = in.readLine()) != null; ) {
            if (line.isEmpty()) continue;
            String[] f = line.split("\t", -1);
            accesses.add(new Access(f[0], nullIfEmpty(f[1]), nullIfEmpty(f[2]), nullIfEmpty(f[3]),
                nullIfEmpty(f[4]), nullIfEmpty(f[5])));
        }

        List<Triple> triples = new ArrayList<>();
        RDFParser.source(nt).lang(Lang.NTRIPLES).parse(new StreamRDFBase() {
            @Override
            public void triple(Triple t) {
                triples.add(t);
            }
        });

        // A flat stream of triples: left unspecified, Jena's stream writer declares quads.
        JellyFormatVariant variant = JellyFormatVariant.builder()
            .options(JellyOptions.BIG_STRICT.clone()
                .setPhysicalType(PhysicalStreamType.TRIPLES)
                .setLogicalType(LogicalStreamType.FLAT_TRIPLES))
            .build();
        Timed<Long> write = timed(runs, () -> {
            try (OutputStream out = new BufferedOutputStream(Files.newOutputStream(jelly))) {
                JellyStreamWriter writer = JellyStreamWriter.create(JenaConverterFactory.getInstance(), variant, out);
                writer.start();
                for (Triple t : triples) writer.triple(t);
                writer.finish();
                out.flush();
                return Files.size(jelly);
            } catch (IOException e) {
                throw new RuntimeException(e);
            }
        });
        Timed<Long> decode = timed(runs, () -> count(jelly, null));
        if (decode.last() != triples.size()) {
            throw new IllegalStateException("Jelly decodes to " + decode.last() + " triples of " + triples.size());
        }

        StringBuilder json = new StringBuilder();
        json.append(String.format(Locale.ROOT,
            "{\"write_seconds\":%s,\"decode_seconds\":%s,\"triples\":%d,\"bytes\":%d,\"frame_size\":%d,\"access\":{",
            write.seconds(), decode.seconds(), decode.last(), write.last(), variant.getFrameSize()));
        for (int i = 0; i < accesses.size(); i++) {
            Access a = accesses.get(i);
            Timed<Long> t = timed(runs, () -> count(jelly, a));
            json.append(i == 0 ? "" : ",").append(String.format(Locale.ROOT,
                "\"%s\":{\"seconds\":%s,\"rows\":%d}", a.name(), t.seconds(), t.last()));
        }
        json.append(String.format(Locale.ROOT, "},\"java\":\"%s\"}", System.getProperty("java.version")));
        System.out.println(json);
    }
}
