export const meta = {
  name: 'session-digest',
  description: 'Answer a question about a long Claude Code or Antigravity CLI session by reading it in chunks and merging the notes',
  whenToUse: 'A question that needs a whole session or range that is too large for one context. args: {plan: <output of `ccm session chunks <s> --json`>, question, bin, dir}',
  phases: [
    { title: 'Read', detail: 'one reader per chunk, medium effort', model: 'sonnet' },
    { title: 'Answer', detail: 'merge the notes into one cited answer, high effort', model: 'opus' },
  ],
}

const { plan, dir } = args
const question = (args.question || '').trim()
const bin = args.bin || 'ccm'
const readModel = args.readModel || 'sonnet'
const answerModel = args.answerModel || 'opus'
const readEffort = args.readEffort || 'medium'
const answerEffort = args.answerEffort || 'high'
if (!plan || !Array.isArray(plan.chunks) || !plan.chunks.length) throw new Error('args.plan must be the JSON printed by `ccm session chunks <s> --json`')
if (!dir) throw new Error('args.dir must be a scratch directory the readers can write chunk files to')

const session = plan.session
const detail = plan.detail || 'calls'
const answerFile = `${dir}/answer.md`
const ask = question || 'No specific question: record what this part of the session was trying to do, what was done, what was decided and why, and where it stood at the end.'

const NOTES = {
  type: 'object',
  properties: {
    evidence: {
      type: 'array',
      description: 'What this chunk says that bears on the question. Empty when it says nothing relevant.',
      items: {
        type: 'object',
        properties: {
          claim: { type: 'string', description: 'One fact, decision, action or outcome, stated plainly' },
          where: { type: 'string', description: 'The turn (#n or its id) or tool call (<turn>.<k>) it comes from' },
          quote: { type: 'string', description: 'The exact words, command, path or error text that supports it, when there is one' },
        },
        required: ['claim', 'where'],
      },
    },
    artifacts: {
      type: 'array',
      description: 'Verbatim identifiers worth keeping: file paths, commands, error strings, commit hashes, ids, config keys and values, URLs',
      items: { type: 'string' },
    },
    digest: { type: 'string', description: 'What happened in this chunk, in order, in under 200 words, whatever the question' },
    open: { type: 'array', description: 'Things left unresolved or unknown at the end of this chunk', items: { type: 'string' } },
  },
  required: ['evidence', 'artifacts', 'digest', 'open'],
}

const ANSWER = {
  type: 'object',
  properties: {
    file: { type: 'string', description: 'The path of the answer file you wrote' },
    summary: { type: 'string', description: 'The answer in under 120 words, for someone who will read the file next' },
    gaps: {
      type: 'array',
      description: 'What the notes do not settle, each in under 30 words: contradictions between chunks, missing chunks, questions the session leaves open',
      items: { type: 'string' },
    },
  },
  required: ['file', 'summary', 'gaps'],
}

const cli = { claude: 'Claude Code', agy: 'the Antigravity CLI' }[plan.provider] || 'a coding-agent CLI'

const readPrompt = c => `You are reading one part of a recorded coding-agent session (a conversation between a user and a coding agent, recorded by ${cli}) so that a question about the whole session can be answered. Other readers have the other parts. You report only what your part contains.

Question: ${ask}

Your part is chunk ${c.i} of ${c.of}: turns #${c.first_turn} to #${c.last_turn}, about ${c.tokens} tokens.

1. Write it to a file:
   ${bin} session read ${session} --from ${c.from} --to ${c.to} --detail ${detail} -o ${dir}/chunk-${c.i}.txt
2. Read that file from start to end with the Read tool, paging with offset and limit until you have seen every line. Do not skim and do not stop early.
3. In the text, a turn starts with a line like "── #13 assistant 8fa93966 · 07-01 14:02 · 4 calls", and each tool call is one line: "▸k Tool: what it did → what came back" (a size, a short result, or ERROR with its first line). When what a call returned matters to the question, fetch it: ${bin} session show ${session} <turn>.<k>, adding --grep '<regex>' -C 2 or --lines a-b when the result is long. Fetch only what you need.

Then report:
- evidence: each thing in your part that bears on the question, with the turn or call it comes from. Prefer the user's own words for what they wanted and decided, and tool output for what actually happened. An assistant's claim that something works is weaker than the test output that shows it: say which one you have.
- artifacts: paths, commands, error text, hashes, ids, keys and values, copied exactly.
- digest: what happened in your part, in order, whatever the question.
- open: what was unresolved when your part ended.

Do not guess at what happened before or after your part, and do not fill gaps: if your part does not say, leave it out.`

phase('Read')
log(`${plan.chunks.length} chunks of session ${session}, readers on ${readModel} at ${readEffort} effort, answer on ${answerModel} at ${answerEffort}`)
const notes = await parallel(
  plan.chunks.map(c => () =>
    agent(readPrompt(c), { label: `chunk ${c.i}/${c.of} #${c.first_turn}–#${c.last_turn}`, phase: 'Read', schema: NOTES, model: readModel, effort: readEffort }),
  ),
)
const missing = plan.chunks.filter((c, i) => !notes[i]).map(c => `chunk ${c.i} (#${c.first_turn}–#${c.last_turn}, ${c.from} → ${c.to})`)
if (missing.length) log(`no notes from: ${missing.join('; ')}`)
if (missing.length === plan.chunks.length) throw new Error('no reader returned notes')

const packed = plan.chunks
  .map((c, i) => {
    const n = notes[i]
    const head = `## Chunk ${c.i} of ${c.of}: turns #${c.first_turn}–#${c.last_turn}`
    if (!n) return `${head}\n(no notes: this reader failed)`
    const evidence = n.evidence.map(e => `- ${e.claim} [${e.where}]${e.quote ? `\n  > ${e.quote}` : ''}`).join('\n') || '(nothing relevant)'
    const artifacts = n.artifacts.map(a => `- ${a}`).join('\n') || '(none)'
    const open = n.open.map(o => `- ${o}`).join('\n') || '(none)'
    return `${head}\nDigest: ${n.digest}\n\nEvidence:\n${evidence}\n\nArtifacts:\n${artifacts}\n\nOpen at the end of the chunk:\n${open}`
  })
  .join('\n\n')

phase('Answer')
const result = await agent(
  `A recorded coding-agent session (recorded by ${cli})${plan.title ? ` ("${plan.title}")` : ''} was too long to read in one piece, so ${plan.chunks.length} readers each read one consecutive chunk and took notes. Their notes follow, in session order. Answer the question from them.

Question: ${ask}

Write the answer to ${answerFile} with the Write tool, as markdown with three sections: "## Answer" (as long as the question needs, citing turns), "## Evidence" (the claims the answer rests on, most important first, each with its turn or call) and "## Gaps". The person who asked reads that file, so put everything there. Then return the file's path, a short summary and the gaps; a long return value is cut off, which is why the answer goes in the file.

Rules:
- Use only what the notes say. Cite the turn or call each point rests on, as the notes give it (for example [#412] or [8fa93966.4]).
- The session moves forward in time: when a later chunk reverses or supersedes an earlier one, the later one is the outcome, and the change of course is itself worth saying.
- Keep paths, commands, error text and ids exactly as written.
- Something marked "open" in one chunk may be resolved in a later one: check before calling it unresolved.
- Under gaps, list what the notes do not settle: chunks that contradict each other, chunks with no notes, and anything the question asks that no chunk covers. If you can say which turns would settle it, say so.
- You can check a detail yourself when two notes disagree and it matters: ${bin} session show ${session} <turn or turn.k>, or ${bin} session find ${session} '<regex>'.

${packed}`,
  { label: 'answer', phase: 'Answer', schema: ANSWER, model: answerModel, effort: answerEffort },
)

return { ...result, missing }
