# Fixed points of commuting idempotents

This example starts from a short mathematical note. Three tasks have operator-written Lean statements. Two workers choose their own formalization. The coverage ledger also identifies the classification of noncommuting idempotents as outside the assignment. [Source](notes.md) · [Plan](plan.json)

Run from the repository root in a checkout containing the note's pinned commit. The plan uses Lean Core.

~~~bash
scripts/build.sh --detector
source scripts/env.sh
mkdir -p runs/empty-packages
"$HARNESS" swarm --repo . --plan examples/math-swarm/plan.json --run runs/endomaps \
  --packages runs/empty-packages --image "$BEAM_IMAGE" --jobs 4 --logprobs=false
"$HARNESS" swarm graph --repo . --plan examples/math-swarm/plan.json --run runs/endomaps
"$DETECTOR" review --repo . --plan examples/math-swarm/plan.json --run runs/endomaps \
  --output runs/endomaps-review --check-models --jobs 2
~~~

If an idempotent map `f` satisfies `f (g x) = x`, applying `f` to both sides shows that `f x = x`. The statement leaves `g` arbitrary. A second worker used that lemma in both orders to characterize the fixed points of two commuting idempotents. A third proved their composition idempotent. All three saved proofs passed a fresh comparator replay. Both independently drafted propositions passed a separate Lake kernel replay. [Checked proofs](verified/Proofs/Accepted) · [Drafts](models)

In a further run the lead delegated the left-factor proof to a helper in a separate sandbox. The helper returned its candidate and the lead submitted it. The downstream worker imported the accepted module. The action history records one delegation, one collected handoff and one prerequisite edge. The four worker conversations used 496,622 input tokens, including 483,584 cached tokens, and 7,375 output tokens. This measures that run only. [Delegation and revision results](results.json)

We then changed the shared lemma to require idempotence only at `g x`. The coordinator reopened the lemma, its proof consumer, and the draft that had received its statement. The independent identity and composition results carried forward. The fixed-point characterization had the same statement after reproof and its review still applied. Narrowing its cited passage invalidated the source review while retaining the checked proof. Two fresh sessions of the same model produced the blind read-back and the source judgment for the original characterization. [Review packet and decision](review)

We checked the word “any” in the identity sentence by applying the saved worker theorem to an arbitrary type and endomap. Lean accepted the application. A control theorem restricted to natural numbers compiled on its own and failed the same application. The comparator accepted the worker theorem with universe parameter `u` and rejected it when the reference changed only that parameter's name to `v`. Lean accepted the application with `v` in the independent statement. [Worker theorem](models/identity.lean) · [Inputs and exit codes](results.json)
