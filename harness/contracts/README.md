# Harness consumer contracts

[Workflow contract v1](v1/workflows.json) describes the CLI workflow names and the successful outcomes each permits. A proof workflow operates on a trusted statement. A draft proposes source for review. An inspection reads the supplied source. A run may also end without a successful outcome.

The provider test compares every entry with the CLI enum and the policies the controller uses. Consumers can qualify a specific harness revision by reading the contract from that checkout. Renaming or removing a supported workflow or changing what counts as verified requires coordinated consumer tests before release.
