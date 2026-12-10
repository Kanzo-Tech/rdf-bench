"""GTFS-Madrid-Bench's upstream CSV mapping, reading its data beside the mapping.

    python fragment.py upstream.rml.ttl [--without-reference-iris] > gtfs.rml.ttl

`upstream.rml.ttl` is `mappings/gtfs-csv.rml.ttl` from oeg-upm/gtfs-bench, unchanged. This
points each source at `data/` beside the mapping instead of `/data/`, and nothing else
changes: every predicate and every join the upstream mapping makes, it still makes. Needs
`rdflib` (Morph-KGC depends on it).

`--without-reference-iris` also removes every predicate-object map whose object is an IRI read
whole from a column (`rml:reference` with `rr:termType rr:IRI`): `foaf:page` three times,
`gtfs:fareUrl` and `gtfs:routeUrl`. fossil at the commit `mapping/driver` pins cannot write a
column of strings where its shape wants an IRI (`type/property-mismatch`), and a template would
percent-encode the URL, so these five leave both sides alike.
"""

import sys

import rdflib

RML = rdflib.Namespace("http://semweb.mmlab.be/ns/rml#")
RR = rdflib.Namespace("http://www.w3.org/ns/r2rml#")


def main():
    g = rdflib.Graph().parse(sys.argv[1], format="turtle")
    for ls, src in list(g.subject_objects(RML.source)):
        g.set((ls, RML.source, rdflib.Literal(str(src).lstrip("/"))))
    if "--without-reference-iris" in sys.argv[2:]:
        for tm, pom in list(g.subject_objects(RR.predicateObjectMap)):
            for om in list(g.objects(pom, RR.objectMap)):
                if (om, RML.reference, None) in g and (om, RR.termType, RR.IRI) in g:
                    pms = list(g.objects(pom, RR.predicateMap))
                    g.remove((tm, RR.predicateObjectMap, pom))
                    for node in [pom, om, *pms]:
                        g.remove((node, None, None))
    sys.stdout.write(g.serialize(format="turtle"))


if __name__ == "__main__":
    main()
