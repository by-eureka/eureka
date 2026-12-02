# Eureka local demo

This is a Lean 4.35.0 project with no external package dependencies. The two
statements in `Demo.lean` are the obligations Eureka must preserve and prove.

1. Open this directory in local VS Code on macOS or Linux, or open a copy on your Linux Remote SSH host.
2. Install the preview for that VS Code extension host.
3. Run **Eureka: Set Up Local Runtime**. On macOS select **Lean core**.
4. Run **Eureka: Configure Model and API Key** and choose:
   - Base URL: `https://api.deepseek.com`
   - Model: `deepseek-flash` (DeepSeek V4.1 Flash)
   - API key stored in VS Code SecretStorage.
   - Allow responses without logprobs.
5. Open `Demo.lean`, run **Eureka: Run Workflow on Current File**, and pick
   `autoprove`. Instructions: `Complete both proofs without changing their statements.`
6. Inspect the live trajectory and review the candidate as plain text. Apply only
   after reviewing it; normal Lean tooling can execute accepted source.

The project proof targets are already configured in `.eureka/project.json`.
Do not put API keys in this folder. A small real-model test may save private run
artifacts under `.eureka/runs/`; those artifacts are excluded from Git.
