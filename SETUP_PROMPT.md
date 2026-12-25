# Set up KochuKunj with your coding agent

Paste everything below the line into Claude Code, Codex, Cursor or any coding agent that can run commands
on your computer. It installs KochuKunj, checks it works and helps you make your first agent.

---

You are installing **KochuKunj** (github.com/AbyvargheseMandapathel/kochukunj), an app that runs AI agents on this
computer, on this machine for me. Follow these steps in order. Ask me before anything that needs admin rights,
and stop and show me the error if a step fails: do not work around a failed step.

1. **Install.** Work out the operating system, then run the official installer:
   - macOS or Linux: `curl -fsSL https://raw.githubusercontent.com/AbyvargheseMandapathel/kochukunj/main/scripts/install.sh | sh`
   - Windows (PowerShell): `irm https://raw.githubusercontent.com/AbyvargheseMandapathel/kochukunj/main/scripts/install.ps1 | iex`

   The installer checks the download's SHA-256 itself. Do not skip or edit that check.

2. **Check it runs.** `GET http://127.0.0.1:8787/api/agents` must answer with JSON (an empty list `[]` is fine).
   If it does not answer within 30 seconds, start it with `kochukunj serve` and check again.

3. **Choose a model.** Ask me which I want to use:
   - **Ollama (local, free):** check `ollama list`. If Ollama is missing, tell me to install it from ollama.com.
     If there are no models, run `ollama pull llama3.2`.
   - **A provider with a key** (Anthropic, OpenAI, Gemini, Groq…): tell me to open KochuKunj and paste the key
     under menu → Providers and keys. **Never ask me for the key in this chat, and never write it to a file.**

4. **Make a first agent.** `POST http://127.0.0.1:8787/api/agents` with JSON:
   - Ollama: `{"name": "Assistant", "backend": "openai-compat", "command": "ollama", "model": "<a model from ollama list>"}`
   - Anthropic key: `{"name": "Assistant", "backend": "anthropic"}`
   - Anything else: `{"name": "Assistant", "backend": "default"}`, then I pick the provider in the agent's settings.

   Then `POST /api/agents/<id>/messages` with `{"text": "Say hello in one sentence."}`, wait a few seconds and
   `GET /api/agents/<id>/messages`. Tell me whether a reply came back.

5. **Finish.** Tell me:
   - to open http://127.0.0.1:8787;
   - that I can pair my phone from the menu → Pair phone;
   - how to update (run the installer again) and how to uninstall
     (`… | sh -s -- --uninstall`, or on Windows `& ([scriptblock]::Create((irm <installer url>))) -Uninstall`).
