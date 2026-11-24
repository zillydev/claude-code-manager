export const meta = {
  name: 'sessions-triage',
  description: 'For the failures that recur most across Claude Code sessions, find the cause of each and the fix',
  whenToUse: 'What keeps failing, and what to change. args: {clusters: <the top rows of `ccm sessions report failures --json`>, bin, dir}',
  phases: [
    { title: 'Investigate', detail: 'one investigator per failure cluster, medium effort', model: 'sonnet' },
    { title: 'Merge', detail: 'group by cause and rank by the report\'s counts, high effort', model: 'opus' },
  ],
}

const { dir } = args
const bin = args.bin || 'ccm'
const clusters = (args.clusters || []).slice(0, args.top || 8)
if (!clusters.length) throw new Error('args.clusters must be rows of `ccm sessions report failures --json`')
if (!dir) throw new Error('args.dir must be a scratch directory for the report')

const CAUSES = ['missing knowledge of a schema or API', 'wrong tool for this machine', 'blocked by the harness', 'slow or flaky remote', 'auth or state', 'agent slip']
const FINDING = {
  type: 'object',
  properties: {
    cause: { type: 'string', enum: CAUSES },
    why: { type: 'string', description: 'What goes wrong, in under 60 words, from what the examples show' },
    examples: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          addr: { type: 'string' },
          got_past: { type: 'boolean', description: 'Whether the reply got past the failure in the turns after it' },
          how: { type: 'string', description: 'What the agent did next, in under 30 words' },
        },
        required: ['addr', 'got_past', 'how'],
      },
    },
    fix: { type: 'string', description: 'The change that would stop it recurring, and where it goes: a check, a hook, a script or CLI change, a skill or note, or an instruction line' },
    same_cluster: { type: 'boolean', description: 'False when the examples fail for different reasons, so the signature groups unrelated failures' },
  },
  required: ['cause', 'why', 'examples', 'fix', 'same_cluster'],
}
const REPORT = {
  type: 'object',
  properties: {
    file: { type: 'string' },
    summary: { type: 'string', description: 'The causes and their fixes in under 120 words' },
  },
  required: ['file', 'summary'],
}

const addresses = c => String(c.examples || '').split(' | ').map(a => a.trim()).filter(Boolean)
const investigate = c => `A tool call fails again and again across one user's recorded Claude Code sessions. Find out why and what would stop it.

What fails: ${c.what}
The failures share this last line (numbers, quoted strings and paths blanked): ${c.signature}
Count: ${c.n} failures in ${c.sessions} sessions, last seen ${c.last_seen}.

Three of them: ${addresses(c).join(' ; ')}

For each address "<sid> <turn>.<k>":
1. ${bin} session show <sid> <turn>.<k>      (the call's whole input and result)
2. ${bin} session read <sid> --from <turn> --detail calls --budget 3k      (what the agent did after it)

Then report the cause (one of: ${CAUSES.join('; ')}), whether the reply got past the failure in each example and how, and the fix. If the three fail for different reasons, say so with same_cluster false and describe the commonest. Report what the examples show; do not guess beyond them.`

phase('Investigate')
log(`${clusters.length} failure clusters, investigators on ${args.readModel || 'sonnet'}, merge on ${args.answerModel || 'opus'}`)
const findings = await parallel(
  clusters.map((c, i) => () =>
    agent(investigate(c), { label: `${i + 1}/${clusters.length} ${c.what}`, phase: 'Investigate', schema: FINDING, model: args.readModel || 'sonnet', effort: args.readEffort || 'medium' }),
  ),
)

const packed = clusters
  .map((c, i) => {
    const f = findings[i]
    const head = `## ${c.what} · ${c.n} failures in ${c.sessions} sessions · last seen ${c.last_seen}\nSignature: ${c.signature}`
    if (!f) return `${head}\n(no finding: this investigator failed)`
    const examples = f.examples.map(e => `- ${e.addr}: ${e.got_past ? 'got past it' : 'did not get past it'} (${e.how})`).join('\n')
    return `${head}\nCause: ${f.cause}${f.same_cluster ? '' : ' (the examples differ: the signature groups unrelated failures)'}\n${f.why}\n${examples}\nFix: ${f.fix}`
  })
  .join('\n\n')

phase('Merge')
const reportFile = `${dir}/triage.md`
const result = await agent(
  `Investigators looked at the tool-call failures that recur most across one user's Claude Code sessions. Their findings follow, each with the count the failures report gave it.

Write ${reportFile} with the Write tool: group the findings by cause, causes ordered by the total failures under them, and within a cause the clusters ordered by their own count. For each cluster keep its count, sessions, last-seen date, signature, the examples with their addresses and the fix written out. Use the counts as given: do not estimate or re-rank. A cluster last seen long ago may have stopped recurring; say so beside it. Start the file with a table of cause, failures, sessions and the one change that would remove most of them. Then return the file's path and a short summary.

${packed}`,
  { label: 'merge', phase: 'Merge', schema: REPORT, model: args.answerModel || 'opus', effort: args.answerEffort || 'high' },
)

return { ...result, missing: clusters.filter((c, i) => !findings[i]).map(c => c.what) }
