// Fake ACP agent for tests: replies, asks permission, can be cancelled, records set_model.
import readline from "node:readline";
const send = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const upd = (u) => send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s1", update: u } });
let turns = 0, mode = "auto", model = "none", waiting = null, permWaiter = null;
readline.createInterface({ input: process.stdin }).on("line", (l) => {
  const m = JSON.parse(l);
  if (m.id === 900 && !m.method) { permWaiter?.(m.result?.outcome?.optionId); return; }
  if (m.method === "session/cancel") { waiting?.(); return; }
  const ok = (result) => send({ jsonrpc: "2.0", id: m.id, result });
  if (m.method === "initialize") ok({ protocolVersion: 1, agentCapabilities: {} });
  else if (m.method === "session/new") ok({ sessionId: "s1", modes: { currentModeId: "auto", availableModes: [{ id: "default" }, { id: "auto" }] } });
  else if (m.method === "session/set_mode") { mode = m.params.modeId; ok({}); }
  else if (m.method === "session/set_model") { model = m.params.modelId; ok({}); }
  else if (m.method === "session/prompt") {
    const text = m.params.prompt[0].text; turns++;
    if (text === "slow") {
      new Promise((r) => (waiting = r)).then(() => ok({ stopReason: "cancelled" }));
      return;
    }
    upd({ sessionUpdate: "tool_call", title: "Working" });
    send({ jsonrpc: "2.0", id: 900, method: "session/request_permission", params: { sessionId: "s1", toolCall: { title: "Run a command" }, options: [{ optionId: "no", kind: "reject_once" }, { optionId: "yes", kind: "allow_once" }] } });
    new Promise((r) => (permWaiter = r)).then((opt) => {
      upd({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: `turn=${turns} perm=${opt} mode=${mode} model=${model} cwd=${process.cwd()} said=${text}` } });
      ok({ stopReason: "end_turn" });
    });
  }
});
