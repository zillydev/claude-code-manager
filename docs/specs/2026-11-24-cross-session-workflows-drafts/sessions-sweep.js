export const meta = {
  name: 'sessions-sweep',
  description: 'Answer a question over many Claude Code sessions by reading a pack of them in chunks and merging checked evidence',
  whenToUse: 'A question that needs judgment across sessions. args: {plan: <output of `ccm sessions pack --json`>, question, bin, dir}',
  phases: [
    { title: 'Read', detail: 'one reader per chunk file, medium effort', model: 'sonnet' },
    { title: 'Answer', detail: 'merge the checked evidence into one cited answer, high effort', model: 'opus' },
  ],
}

const { plan, dir } = args
const question = (args.question || '').trim()
const bin = args.bin || 'ccm'
const readModel = args.readModel || 'sonnet'
const answerModel = args.answerModel || 'opus'
if (!plan || !Array.isArray(plan.chunks) || !plan.chunks.length) throw new Error('args.plan must be the JSON printed by `ccm sessions pack --json`')
if (!question) throw new Error('args.question is required: a sweep reads for one question')
if (!dir) throw new Error('args.dir must be a scratch directory the readers can write evidence files to')

const answerFile = `${dir}/answer.md`
const FORMAT = {
  prompts: 'Each session starts with a line "══ <sid> · <project> · <dates> · N prompts". Each prompt is a block: an address line "<sid> <turn id> #n · <time>", then "reply:" (the end of the assistant reply the user was answering) or "last call:" (the tool call that was running), then the user\'s own words on lines starting with ">".',
  outline: 'Each session starts with a line "══ <sid> · <project> · <dates> · N prompts". Each line after it is one prompt or one reply: "#n <kind> <turn id> <time>" and, for a reply, its tools, size and closing text.',
  read: 'Each session starts with a line "══ <sid> · <project> · <dates> · N prompts". A turn starts with "── #n <kind> <turn id> · <time>", and each tool call is one line "▸k Tool: what it did → what came back".',
}

const EVIDENCE = {
  type: 'object',
  properties: {
    file: { type: 'string', description: 'The evidence file you wrote, after `check --fix`' },
    kept: { type: 'integer', description: 'Lines that are ok or moved after the check' },
    dropped: { type: 'integer', description: 'Lines the check marked ambiguous or missing, which you removed' },
    digest: { type: 'string', description: 'What this chunk says about the question, in under 150 words; say so plainly if it says nothing' },
  },
  required: ['file', 'kept', 'dropped', 'digest'],
}

const ANSWER = {
  type: 'object',
  properties: {
    file: { type: 'string', description: 'The path of the answer file you wrote' },
    summary: { type: 'string', description: 'The answer in under 120 words, for someone who will read the file next' },
    gaps: { type: 'array', description: 'What the evidence does not settle, each in under 30 words', items: { type: 'string' } },
  },
  required: ['file', 'summary', 'gaps'],
}

const readPrompt = c => `You are reading one part of a pack of recorded Claude Code sessions (conversations between one user and a coding agent) so that a question about all of them can be answered. Other readers have the other parts. You report only what your part contains.

Question: ${question}

Your part is chunk ${c.i} of ${c.of}: ${c.sessions} sessions, about ${c.tokens} tokens, in ${c.file}.
${FORMAT[plan.view] || FORMAT.prompts}

1. Read ${c.file} from start to end with the Read tool, paging with offset and limit until you have seen every line. Do not skim and do not stop early.
2. Write what bears on the question to ${dir}/evidence-${c.i}.jsonl, one JSON object per line: {"addr": "<sid> #n", "quote": "<the exact words from that turn, at least 20 characters where the turn has them>", "claim": "<what it shows, in one plain sentence>"}. Take addr from the address line of the turn the words are in. Quote; do not paraphrase inside "quote".
3. Check your own addresses: ${bin} sessions check ${dir}/evidence-${c.i}.jsonl --fix
   It corrects a quote found on one nearby turn and adds a "check" field to any line it could not place. Remove every line that has a "check" field, then run the check again until it reports only ok.
4. When a claim depends on what a tool returned or on a reply you only see the end of, fetch it before you write the line: ${bin} session show <sid> <turn id or turn.k>.

Each session is its own conversation. Do not connect one to another, and do not guess at what a session held outside what you read.`

phase('Read')
log(`${plan.chunks.length} chunks of the ${plan.view} view, about ${plan.totals.tokens} tokens over ${plan.totals.sessions} sessions; readers on ${readModel}, answer on ${answerModel}`)
const notes = await parallel(
  plan.chunks.map(c => () =>
    agent(readPrompt(c), { label: `chunk ${c.i}/${c.of}`, phase: 'Read', schema: EVIDENCE, model: readModel, effort: args.readEffort || 'medium' }),
  ),
)
const missing = plan.chunks.filter((c, i) => !notes[i]).map(c => `chunk ${c.i} (${c.first} → ${c.last})`)
if (missing.length) log(`no evidence from: ${missing.join('; ')}`)
if (missing.length === plan.chunks.length) throw new Error('no reader returned evidence')

const files = notes.map((n, i) => (n ? `- ${n.file}: ${n.kept} checked lines from chunk ${plan.chunks[i].i}. ${n.digest}` : `- chunk ${plan.chunks[i].i}: no evidence, this reader failed`)).join('\n')
const notRead = plan.totals.not_read || {}

phase('Answer')
const result = await agent(
  `${plan.chunks.length} readers each read one part of a pack of recorded Claude Code sessions (${plan.totals.sessions} sessions, the ${plan.view} view) and wrote the evidence they found for a question, as JSON lines of {addr, quote, claim}. Every line left in their files was checked: the quote is in the turn its address names. Answer the question from those files.

Question: ${question}

Evidence files:
${files}

Read every evidence file whole. Write the answer to ${answerFile} with the Write tool, as markdown with three sections: "## Answer", "## Evidence" (the points the answer rests on, most sessions first, each with its addresses) and "## Gaps". Then return the file's path, a short summary and the gaps.

Rules:
- The sessions are independent conversations. Nothing in one supersedes another, and something left open in one is not resolved by a later one.
- The same finding in several sessions is a count, not a repeat: for each point say how many sessions and which projects it rests on, counting from the addresses (the first word of an address is the session; the project is on the session's "══" line, which ${bin} sessions list also gives).
- Use only what the evidence lines say, and cite addresses as written ("59a0dc6a #412"). Keep quotes exact.
- You can check a detail yourself: ${bin} session show <sid> <turn>, or count with ${bin} sessions sql "<select>" (${bin} sessions schema describes the views). Take any ranking from counts, never from an impression.
- Under gaps, list chunks with no evidence, what the question asks that no chunk covers, and what the pack did not read: ${notRead.subagents || 0} subagent transcripts, ${notRead.workflows || 0} workflow runs, ${notRead.failed_to_load || 0} sessions that failed to load.`,
  { label: 'answer', phase: 'Answer', schema: ANSWER, model: answerModel, effort: args.answerEffort || 'high' },
)

return { ...result, missing }
