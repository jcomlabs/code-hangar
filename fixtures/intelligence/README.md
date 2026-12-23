# Local model test texts

`corpus-v1.json` holds invented texts only: six calibration projects and nineteen
different test projects. Nothing comes from a real project, and no project is in both
groups. The cases include unique data, edited dependencies, shared weights, external
references, Spanish text and hostile names.

The offline `qualify` example of `crates/hangar-intelligence` runs a model over them and
records every label score, every abstention and the time each answer took, for three closed
questions. The limits are fixed before the run: a score of at least 0.8 and a margin of at
least 0.2.

A model's score is never a safety decision: whether a file can be deleted doesn't depend on
it.
