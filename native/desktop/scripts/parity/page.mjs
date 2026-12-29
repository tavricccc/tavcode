// Runs the script from stdin in the isolated Electron page and prints its result.
import fs from "node:fs";
const targets = await (await fetch(`http://127.0.0.1:${process.argv[2]}/json`)).json();
const socket = new WebSocket(targets.find((t) => t.type === "page").webSocketDebuggerUrl);
await new Promise((resolve) => (socket.onopen = resolve));
socket.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression: `(async()=>{${fs.readFileSync(0, "utf8")}})()`, awaitPromise: true, returnByValue: true } }));
const { result } = await new Promise((resolve) => (socket.onmessage = (e) => resolve(JSON.parse(e.data))));
if (result.exceptionDetails) { console.error(result.exceptionDetails.exception?.description); process.exitCode = 1; }
else console.log(typeof result.result.value === "string" ? result.result.value : JSON.stringify(result.result.value, null, 1));
socket.close();
