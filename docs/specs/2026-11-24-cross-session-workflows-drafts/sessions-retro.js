export const meta = {
  name: 'sessions-retro',
  description: 'Find what the user had to correct across their Claude Code sessions, and the change to the harness that would have prevented each',
  whenToUse: 'A retro of a project or period. args: {plan: <output of `ccm sessions pack --view prompts --json`>, reports: {stops, repeats, questions, failures: <file>}, harness: {global: [paths], projects: {<cwd>: [paths]}}, bin, dir}',
  phases: [
    { title: 'Read', detail: 'one reader per chunk of prompts, medium effort', model: 'sonnet' },
    { title: 'Cluster', detail: 'group the moments into patterns, high effort', model: 'opus' },
    { title: 'Verify', detail: 'one skeptic per pattern, medium effort', model: 'sonnet' },
    { title: 'Report', detail: 'rank by sessions affected and write the changes out, high effort', model: 'opus' },
  ],
}

const { plan, dir } = args
const bin = args.bin || 'ccm'
const reports = args.reports || {}
const harness = args.harness || { global: [], projects: {} }
const light = args.readModel || 'sonnet'
const heavy = args.answerModel || 'opus'
if (!plan || plan.view !== 'prompts' || !Array.isArray(plan.chunks) || !plan.chunks.length) throw new Error('args.plan must be the JSON printed by `ccm sessions pack --view prompts --json`')
if (!dir) throw new Error('args.dir must be a scratch directory')

// Past this many tokens of observations one clustering pass loses the tail, so cluster per project and merge.
const ONE_PASS = 60000
const KINDS = ['correction', 'redirect', 'repeat', 'missing-knowledge', 'standing-preference', 'env-state', 'manual-step', 'approval-nudge']
const MECHANISMS = 'a check, lint or test; then a hook; then a script or CLI change; then a skill or knowledge-base note; a sentence in an instruction file last'

const OBSERVED = {
  type: 'object',
  properties: {
    file: { type: 'string', description: 'The observations file you wrote, after `check --fix`' },
    kept: { type: 'integer' },
    dropped: { type: 'integer', description: 'Lines the check could not place, which you removed' },
    chars: { type: 'integer', description: 'The size of the file in characters' },
    projects: { type: 'array', items: { type: 'string' }, description: 'The projects your observations come from' },
  },
  required: ['file', 'kept', 'dropped', 'chars', 'projects'],
}
const PATTERNS = {
  type: 'object',
  properties: {
    patterns: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          name: { type: 'string', description: 'What kept happening, in under 12 words' },
          what: { type: 'string', description: 'The pattern in under 60 words: what the agent did and what the user had to do about it' },
          moments: { type: 'array', items: { type: 'string' }, description: 'Addresses of the observations it rests on, as written in the files' },
          report_rows: { type: 'array', items: { type: 'string' }, description: 'Rows of the stops, repeats, questions or failures reports that show the same thing, quoted' },
          projects: { type: 'array', items: { type: 'string' } },
          mechanism: { type: 'string', description: 'The lowest mechanism that would have prevented it' },
          change: { type: 'string', description: 'That change written out: the rule, the hook, the script, the note' },
        },
        required: ['name', 'what', 'moments', 'projects', 'mechanism', 'change'],
      },
    },
  },
  required: ['patterns'],
}
const VERDICT = {
  type: 'object',
  properties: {
    verdict: { type: 'string', enum: ['new', 'covered', 'not-a-pattern'] },
    why: { type: 'string', description: 'What you read that decides it, in under 80 words' },
    rule: { type: 'string', description: 'For covered: the rule that already exists, quoted with its file' },
    change: { type: 'string', description: 'The change to make, corrected by what you read; for covered, a stronger mechanism than the rule that failed' },
  },
  required: ['verdict', 'why', 'change'],
}
const REPORT = {
  type: 'object',
  properties: { file: { type: 'string' }, summary: { type: 'string', description: 'The top patterns and their changes in under 150 words' } },
  required: ['file', 'summary'],
}

const sessions = moments => new Set(moments.map(m => String(m).trim().split(/\s+/)[0])).size
const reportFiles = Object.entries(reports).map(([name, file]) => `- ${name}: ${file}`).join('\n') || '(none given)'

const readPrompt = c => `You are reading what one user typed across many recorded Claude Code sessions, to find the moments the agent or its setup let them down. Other readers have the other parts.

Your part is chunk ${c.i} of ${c.of}: ${c.sessions} sessions, ${c.prompts} prompts, in ${c.file}.
Each session starts with "══ <sid> · <project> · <dates> · N prompts". Each prompt is a block: an address line "<sid> <turn id> #n · <time>" (with "after-interrupt" when the user had just stopped the agent, and "sdk" when a script, not a person, sent it), then "reply:" (the end of the assistant reply being answered) or "last call:" (the tool call that was running), then the user's words on lines starting with ">".

1. Read ${c.file} from start to end with the Read tool, paging until you have seen every line.
2. Write one JSON line to ${dir}/observations-${c.i}.jsonl for each moment the harness let the user down:
   {"kind": <one of ${KINDS.join(', ')}>, "addr": "<sid> #n", "project": "<project>", "quote": "<the user's exact words, 20 characters or more where they typed that much>", "agent_did": "<what the agent had done or asked, under 20 words>", "needs_context": <true when the prompt alone does not show what went wrong>}
   correction: the user says the agent did it wrong. redirect: the user changes its course. repeat: the user says again what they already said. missing-knowledge: the user supplies a fact the agent should have had. standing-preference: the user states how they always want something. env-state: the user reports the state of their machine or accounts the agent was waiting on. manual-step: the user does, or is told to do, something the agent could have done. approval-nudge: the user only says go on.
3. Skip ordinary prompts (a new task, a question, a thank-you) and every prompt of a session whose prompts are marked "sdk".
4. Check your addresses: ${bin} sessions check ${dir}/observations-${c.i}.jsonl --fix
   Remove every line it gave a "check" field, and run it again until every line is ok.`

const clusterPrompt = (files, scope) => `Readers went through what one user typed across their recorded Claude Code sessions and wrote down each moment the agent or its setup let them down, as JSON lines of {kind, addr, project, quote, agent_did, needs_context}. Every quote was checked against the turn its address names.

Observation files (read each whole${scope ? `; use only the lines whose project is "${scope}"` : ''}):
${files.map(f => `- ${f}`).join('\n')}

Reports over the same sessions, counted from the session store (read each; their rows are counts you can rest on):
${reportFiles}

Group the observations and report rows into patterns: the same failure of the agent or its instructions, seen in several moments. A pattern needs two moments or more; leave one-offs out. For each, list the addresses it rests on and its projects, and propose the lowest mechanism that would have prevented it, in this order: ${MECHANISMS}. Write the change out. When needs_context is true and the pattern hangs on that moment, read it first: ${bin} session read <sid> --from <n> --to <n> --detail calls.
The sessions are independent conversations: the same thing in five sessions is five moments, not one.`

phase('Read')
log(`${plan.chunks.length} chunks, ${plan.totals.prompts} prompts in ${plan.totals.sessions} sessions; readers and verifiers on ${light}, cluster and report on ${heavy}`)
const read = await parallel(
  plan.chunks.map(c => () => agent(readPrompt(c), { label: `chunk ${c.i}/${c.of}`, phase: 'Read', schema: OBSERVED, model: light, effort: 'medium' })),
)
const done = read.filter(Boolean)
if (!done.length) throw new Error('no reader returned observations')
const files = done.map(r => r.file)
const tokens = done.reduce((n, r) => n + r.chars, 0) / 4

phase('Cluster')
let patterns
if (tokens <= ONE_PASS) {
  patterns = (await agent(clusterPrompt(files, null), { label: 'cluster', phase: 'Cluster', schema: PATTERNS, model: heavy, effort: 'high' })).patterns
} else {
  const projects = [...new Set(done.flatMap(r => r.projects))]
  log(`about ${Math.round(tokens / 1000)}K tokens of observations: clustering ${projects.length} projects apart, then merging`)
  const per = await parallel(projects.map(p => () => agent(clusterPrompt(files, p), { label: `cluster ${p}`, phase: 'Cluster', schema: PATTERNS, model: heavy, effort: 'high' })))
  const found = per.filter(Boolean).flatMap(r => r.patterns)
  patterns = (
    await agent(
      `Patterns were found project by project in one user's Claude Code sessions. Merge the ones that are the same failure seen in several projects: join their moments, report rows and projects, and keep the lowest mechanism (${MECHANISMS}). Keep the rest as they are. Drop nothing.\n\n${JSON.stringify(found, null, 1)}`,
      { label: 'merge clusters', phase: 'Cluster', schema: PATTERNS, model: heavy, effort: 'high' },
    )
  ).patterns
}

phase('Verify')
const harnessFor = p => [...harness.global, ...p.projects.flatMap(name => Object.entries(harness.projects).filter(([cwd]) => cwd.endsWith(`/${name}`) || cwd === name).flatMap(([, paths]) => paths))]
const verdicts = await parallel(
  patterns.map(p => () =>
    agent(
      `Someone claims this is a recurring failure in one user's Claude Code sessions, and proposes a fix. Try to refute it.

Pattern: ${p.name}
${p.what}
Moments: ${p.moments.join(' ; ')}
Proposed (${p.mechanism}): ${p.change}

1. Read two or three of the moments, with what led up to each: ${bin} session read <sid> --from <n - 3> --to <n + 1> --detail calls   (an address is "<sid> #n")
2. Read the instruction files, skills, hooks and checks that already apply:
${harnessFor(p).map(f => `   - ${f}`).join('\n') || '   (none listed)'}

Verdict:
- not-a-pattern: the moments are not the same thing, or the user was not let down.
- covered: a rule for this already exists (quote it, with its file) and it happened anyway, so the mechanism is too weak. Say what stronger mechanism would hold, in this order: ${MECHANISMS}.
- new: nothing covers it. Correct the proposed change by what you read.`,
      { label: p.name, phase: 'Verify', schema: VERDICT, model: light, effort: 'medium' },
    ),
  ),
)

const ranked = patterns
  .map((p, i) => ({ ...p, sessions: sessions(p.moments), verdict: verdicts[i] }))
  .filter(p => !p.verdict || p.verdict.verdict !== 'not-a-pattern')
  .sort((a, b) => b.sessions - a.sessions || b.moments.length - a.moments.length)
const dropped = patterns.length - ranked.length

phase('Report')
const reportFile = `${dir}/retro.md`
const result = await agent(
  `Write a retro of one user's Claude Code sessions to ${reportFile} with the Write tool. The patterns below are already ranked by the number of sessions each was seen in, counted from their addresses: keep that order and those counts. For each: its name, the sessions and moments counts and its projects, what kept happening, two or three of its moments quoted with their addresses (the quotes are in the observation files: ${files.join(', ')}), the report rows that show it, the verdict (new, or covered with the existing rule quoted), and the change written out so it can be applied as it stands. Start with a table of pattern, sessions, verdict and mechanism. End with what the retro did not read: ${plan.totals.not_read ? JSON.stringify(plan.totals.not_read) : 'unknown'}, and ${dropped} proposed patterns a verifier refuted. Propose changes; change no file but the report. Then return the file's path and a short summary.

${JSON.stringify(ranked, null, 1)}`,
  { label: 'report', phase: 'Report', schema: REPORT, model: heavy, effort: 'high' },
)

return { ...result, patterns: ranked.length, refuted: dropped, missing: plan.chunks.filter((c, i) => !read[i]).map(c => c.i) }
