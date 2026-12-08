---
name: gowork-local-llm
description: Use the gowork CLI with a local OpenAI-compatible model to summarize files, extract structured data, clean logs or datasets, and perform repetitive text transformations. Use this skill when the task can be delegated to a local model and the output can be checked against the input.
---

# GoWork Local LLM

Check that `gowork --version` works and that GoWork is configured for a running local OpenAI-compatible backend. GoWork reads `~/.gowork/config.toml`; `GOWORK_BASE_URL` and `GOWORK_MODEL` can override the endpoint and model. See the [GoWork README](https://github.com/go7th/gowork) for setup.

Install the version that includes terminal Markdown rendering when needed:

```bash
cargo install --git https://github.com/go7th/gowork --tag v1.0.3 --locked --force
```

## Process local input

- Use a configured `summarize` role for file summaries or pass `--no-tools` for a direct text transformation.
- Feed data via `--file` or stdin. For long input, select the relevant sections first. Ask for specific output fields or a length limit.
- Check extracted fields, counts, and examples against the source before using the result downstream. Keep the configured endpoint local for private inputs unless the user authorizes another destination.

```bash
gowork --no-tools --file ./app.log -p 'List the distinct errors and their frequency.'
gowork --no-tools --file ./notes.txt -p 'Summarize the observations as Markdown.' > summary.md
```

## Interactive display

Run `gowork` without a prompt to open the interactive shell. The footer shows the model, working directory, and active tools. Interactive output formats Markdown headings, bold text, inline code, and fenced code blocks as each line arrives. Redirected output preserves the original Markdown for saving or further processing.
