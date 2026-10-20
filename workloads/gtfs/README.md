# GTFS-Madrid-Bench

The usual benchmark for knowledge-graph construction (Chaves-Fraga et al., *Journal of Web
Semantics* 65, 2020), in its CSV distribution. Every benchmark here that needs a real graph reads
this one, so that their tables describe the same triples.

| file | what it is |
|---|---|
| `generate.sh <scale> <dir>` | the benchmark's own generator, from its Docker image pinned by digest; writes ten CSV files into `<dir>` |
| `upstream.rml.ttl` | the benchmark's `mappings/gtfs-csv.rml.ttl`, unchanged, in legacy RML |
| `fragment.py` | that mapping, reading its data from `data/` beside it instead of `/data/` |
| `gtfs.shex`, `gtfs.fossil` | the same graph as a fossil program, one mapping per upstream triples map |
| `data/<scale>/` | the kept generation of that scale, the CSV every suite reads |
| `data/<scale>.nt.gz`, `.json` | its triples, canonical N-Triples sorted and deduplicated, with the engine and version that wrote them, the count and the SHA-256 (`mapping/publish_nt.py`) |

The generator is not deterministic: two generations at scale 1 gave 388,558 and 395,953 triples.
So one generation is kept, `data/<scale>/`, and every suite reads it; a scale with no directory
there is generated afresh, and its figures compare with nothing else's. `data/1/` is the
generation of 395,953 triples. On it fossil, Morph-KGC and SDM-RDFizer write the same triples,
value for value (`mapping/`), and their N-Triples is the input a storage benchmark starts from.

`generate.sh` needs Docker; in a container without a running daemon, start `dockerd` first.
