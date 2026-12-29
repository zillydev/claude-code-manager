import { spawn } from "node:child_process"

// OpenCode waits for a hook without a limit, and the script gives ccm up to 4 s.
const LIMIT = 5000

const ask = (call) =>
  new Promise((resolve) => {
    // The server's own folder may be gone, and a blocking spawn would stop all its sessions.
    const child = spawn("/bin/sh", [SCRIPT], { cwd: call.cwd, stdio: ["pipe", "pipe", "ignore"] })
    let out = ""
    const timer = setTimeout(() => {
      child.kill("SIGKILL")
      resolve("")
    }, LIMIT)
    child.on("error", () => resolve(""))
    child.on("close", () => {
      clearTimeout(timer)
      resolve(out)
    })
    child.stdout.setEncoding("utf8")
    child.stdout.on("data", (text) => (out += text))
    child.stdin.on("error", () => {})
    child.stdin.end(JSON.stringify(call))
  })
    .then(JSON.parse)
    .catch(() => undefined)

export default {
  id: "ccm.guard",
  setup: async (ctx) => {
    await ctx.tool.hook("execute.before", async (event) => {
      const answer = await ask({ cwd: ctx.location.directory, tool_name: event.tool, tool_input: event.input })
      if (answer?.decision !== "allow") throw new Error(answer?.reason ?? UNAVAILABLE)
    })
  },
}
