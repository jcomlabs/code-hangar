# Local interpretation pilot corpus

`corpus-v1.json` contains synthetic, authorized text only: six calibration projects
and nineteen different test projects. No user documents or real project snippets
are included. Project IDs are disjoint across splits. Labels include unique data,
edited dependencies, shared weights, external references, Portuguese and hostile
names. It is a pilot diagnostic set, not a statistically sufficient release test.

Run the offline `qualify` Rust example with the pinned model resources and runtime.
It records all label scores, abstentions and end-to-end inference durations for
three closed questions. Thresholds are fixed at score >= 0.8 and margin >= 0.2;
they have not been tuned to make the test partition pass.

The initial configuration does not qualify any pack. Do not reinterpret abstention
as correctness or model scores as filesystem safety. Further label/prompt or
calibration changes need an independent, expanded held-out corpus before promotion.
The current heuristic baseline and native 8 GB measurements remain to be evaluated.
