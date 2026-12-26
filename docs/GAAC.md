# GAAC inference over HTTP and native OASP

Octos supports two ways to reach GAAC from `octos chat`. Both examples use the same model ID and prompt. Use an account authorized for the chosen endpoint and model.

| Transport | `--api-type` | `--base-url` |
|---|---|---|
| OpenAI-compatible Chat Completions | `openai` | `https://infer.gaac.cloud/v1` |
| Native OASP WebSocket | `oasp` | `wss://infer.gaac.cloud/v1/oasp/ws` |

## Run one turn

Set `GAAC_API_KEY` through your secret manager and set `GAAC_MODEL` to the model ID assigned to your account. These names belong to the shell examples. Each command maps them to Octos explicitly. Use fresh data directories to isolate the two runs from saved fallback routes.

```bash
: "${GAAC_API_KEY:?Set GAAC_API_KEY}" "${GAAC_MODEL:?Set GAAC_MODEL}"
OCTOS_DATA_DIR="$HOME/.octos-gaac-http" OCTOS_API_KEY="$GAAC_API_KEY" \
  octos chat --api-type openai --base-url https://infer.gaac.cloud/v1 \
  --model "$GAAC_MODEL" --temperature 0 --session example --json \
  --prompt 'What is the difference between a Rust crate and a package?'
```

The HTTP client appends the Chat Completions path. For OASP, supply the complete WebSocket endpoint. Clear any OASP temperature override for a comparison.

```bash
OCTOS_DATA_DIR="$HOME/.octos-gaac-oasp" OCTOS_API_KEY="${GAAC_API_KEY:?}" \
  OASP_TEMPERATURE= octos chat --api-type oasp \
  --base-url wss://infer.gaac.cloud/v1/oasp/ws \
  --model "${GAAC_MODEL:?}" --temperature 0 --session example --json \
  --prompt 'What is the difference between a Rust crate and a package?'
```

Check the exit status and inspect `text`, `model` and `usage`. To verify continuity, repeat the OASP command with the same session ID and change the prompt to `Give an example of the distinction we just discussed.` To exercise tools in a trusted checkout, ask the agent to read a named source file and cite a specific function. Confirm the actual tool result and the answer against the file.

## What happens on the wire

The [native adapter](../crates/octos-llm/src/oasp.rs) uses `oasp-sdk` for `OASP/1.0-draft`. It negotiates `oasp/hello`, sends `task.submit` and consumes `task/event` updates until completion, cancellation, failure or deadline expiry. A provider can carry multiple tasks on one connection. When context reuse is available, subsequent requests can send a context ID and the new messages.

The local `--session` ID names conversation history. A remote `ctx_id` belongs to the inference service. Octos checks saved context metadata against the model, endpoint and conversation before reuse. If the service supplies a pre-warmed root, `--ctx-id` takes precedence over `OASP_SHARED_CTX_ID` for the first turn. If that root is refused, the adapter can submit the full request.

Optional process-wide controls include `OASP_GROUP_ID`, `OASP_SEED`, `OASP_TEMPERATURE`, `OASP_SCHEDULE_CLASS` and `OASP_PRIORITY`. Leave these unset unless the deployment supports them. See [configuration](CONFIGURATION.md) for route and credential selection.

## Diagnose a failed request

| Observation | Check |
|---|---|
| HTTP 401 or 403 | Confirm the credential, model access and target host. Check for a stale `OCTOS_API_KEY`. |
| HTTP 404 | Check the base path. For HTTP use `/v1` once. For OASP include `/v1/oasp/ws`. |
| WebSocket upgrade fails | Check TLS, proxy support for WebSocket upgrades and the OASP route. |
| HTTP 502 or 503 | Check `https://infer.gaac.cloud/health` and `https://infer.gaac.cloud/v1/oasp/health` separately. A gateway can respond while its upstream is unavailable. |
| Text succeeds but tools fail | Check the selected model's tool support, the transport and the local approval or sandbox error. |

Health responses establish service availability only at the time of the check. Verify inference with a complete turn. For performance comparisons, follow [the measurement notes](TESTING.md#comparing-inference-runs).
