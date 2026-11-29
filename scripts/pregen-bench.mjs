// Runs a server, waits until it is ready, sends the pregen commands and prints time and peak RSS
// as JSON. Used by scripts/pregen-bench.ps1.
// usage: node pregen-bench.mjs <cwd> <ready-regex> <done-regex> <commands;separated> <timeout-seconds> -- <exe> [args...]
import { spawn, execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";

const [cwd, ready, done, commands, timeout, sep, exe, ...args] = process.argv.slice(2);
const deadline = Number(timeout) * 1000;
if (sep !== "--" || !(deadline > 0)) {
  throw new Error("usage: node pregen-bench.mjs <cwd> <ready> <done> <commands> <timeout-seconds> -- <exe> [args...]");
}
const log = `${cwd}/bench.log`;
const child = spawn(exe, args, { cwd, stdio: ["pipe", "pipe", "pipe"] });
let peak = 0;
let started = 0;
const rss = () => {
  try {
    const out = execFileSync("tasklist", ["/FI", `PID eq ${child.pid}`, "/FO", "CSV", "/NH"]).toString();
    const bytes = Number(out.split('","')[4]?.replace(/[^\d]/g, "")) * 1024;
    if (bytes) peak = Math.max(peak, bytes);
    return bytes || 0;
  } catch {
    return 0;
  }
};
const sampler = setInterval(rss, 1000);
const ansi = new RegExp(String.fromCharCode(27) + "\\[[0-9;]*m", "g");
let phase = "boot";
let idle = 0;
// Ask the server to stop, then kill it if it does not exit in time.
const stop = (grace) => {
  if (child.stdin.writable) child.stdin.write("stop\n");
  setTimeout(() => child.kill(), grace).unref();
};
// The server can exit before a late write reaches it.
child.stdin.on("error", () => {});
// Progress lines keep coming while generation is stuck, so bound the whole run instead.
const watchdog = setTimeout(() => {
  console.error(`No result after ${timeout} s (during ${phase}); stopping the server`);
  phase = "timed out";
  stop(30000);
}, deadline);
const onLine = (line) => {
  appendFileSync(log, line + "\n");
  if (phase === "boot" && new RegExp(ready).test(line)) {
    phase = "run";
    idle = rss();
    started = Date.now();
    for (const c of commands.split(";")) child.stdin.write(c + "\n");
  } else if (phase === "run" && new RegExp(done).test(line)) {
    phase = "done";
    clearTimeout(watchdog);
    const secs = (Date.now() - started) / 1000;
    rss();
    const result = line.replace(ansi, "").replace(/^.*\[Chunky\] /, "");
    console.log(JSON.stringify({ secs, idle_mb: Math.round(idle / 2 ** 20), peak_mb: Math.round(peak / 2 ** 20), result }));
    stop(60000);
  }
};
// One buffer per stream, so a partial stdout line never joins a stderr line.
for (const stream of [child.stdout, child.stderr]) {
  let buf = "";
  stream.on("data", (d) => {
    buf += d.toString();
    let i;
    while ((i = buf.indexOf("\n")) >= 0) {
      onLine(buf.slice(0, i).replace(/\r$/, ""));
      buf = buf.slice(i + 1);
    }
  });
  stream.on("end", () => {
    if (buf) onLine(buf.replace(/\r$/, ""));
  });
}
child.on("error", (error) => {
  console.error(error.message);
  process.exitCode = 1;
});
child.on("close", (code) => {
  clearInterval(sampler);
  clearTimeout(watchdog);
  if (phase === "timed out") {
    console.error("See " + log);
    process.exitCode = 1;
  } else if (phase !== "done" || code !== 0) {
    console.error("Server exited during " + phase + " (code " + code + "); see " + log);
    process.exitCode = 1;
  }
});
