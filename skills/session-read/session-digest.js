export const meta = {
  name: 'session-digest',
  description: 'Read a long Claude Code, Antigravity CLI, or Codex CLI session in chunks and merge cited notes',
  whenToUse: 'Whole-session or long-range question too large for one context. args: {plan: <`ccm session chunks <s> --json`>, question, bin, dir}',
  phases: [
    { title: 'Read', detail: 'one reader per chunk, medium effort', model: 'sonnet' },
    { title: 'Answer', detail: 'merge cited notes, high effort', model: 'opus' },
  ],
}

const { plan, dir } = args
const question = (args.question || '').trim()
const bin = args.bin || 'ccm'
const readModel = args.readModel || 'sonnet'
const answerModel = args.answerModel || 'opus'
const readEffort = args.readEffort || 'medium'
const answerEffort = args.answerEffort || 'high'
if (!plan?.chunks?.length) throw new Error('args.plan must be the JSON from `ccm session chunks <s> --json`')
if (!dir) throw new Error('args.dir must be a scratch directory')

const q = s => `'${String(s).replace(/'/g, `'\\''`)}'`
const session = plan.session
const detail = plan.detail || 'calls'
const answerFile = `${dir}/answer.md`
const ask = question || 'No specific question: record the goal, work done, decisions and rationale, and ending state.'
const cli = { claude: 'Claude Code', agy: 'the Antigravity CLI', codex: 'Codex CLI' }[plan.provider] || 'a coding-agent CLI'

const NOTES = {
  type: 'object',
  properties: {
    evidence: {
      type: 'array',
      description: 'Items bearing on the question (empty if none)',
      items: {
        type: 'object',
        properties: {
          claim: { type: 'string', description: 'Fact, decision, action, or outcome; distinguish assistant claims from tool output/user replies' },
          where: { type: 'string', description: 'Turn number without # (e.g. 412), turn id, or call (<turn>.<k>)' },
          quote: { type: 'string', description: 'Exact supporting words, command, path, or error' },
        },
        required: ['claim', 'where'],
      },
    },
    artifacts: { type: 'array', description: 'Verbatim paths, commands, errors, hashes, ids, config keys/values, URLs', items: { type: 'string' } },
    digest: { type: 'string', description: 'Chronological summary of this chunk (<200 words)' },
    open: { type: 'array', description: 'Unresolved items at chunk end', items: { type: 'string' } },
  },
  required: ['evidence', 'artifacts', 'digest', 'open'],
}

const ANSWER = {
  type: 'object',
  properties: {
    file: { type: 'string', description: 'Path of the markdown answer file written' },
    summary: { type: 'string', description: 'Answer in <120 words for someone reading the file next' },
    gaps: { type: 'array', description: 'Unsettled items (<30 words each): contradictions, missing chunks, open questions', items: { type: 'string' } },
  },
  required: ['file', 'summary', 'gaps'],
}

const readPrompt = c => `Read chunk ${c.i}/${c.of} (turns #${c.first_turn}–#${c.last_turn}, ~${c.tokens} tok) of a ${cli} session; report only what your chunk contains.

Question: ${ask}

1. Export: mkdir -p ${q(dir)} && ${q(bin)} session read ${q(session)} --from ${q(c.from)} --to ${q(c.to)} --detail ${q(detail)} -o ${q(`${dir}/chunk-${c.i}.txt`)}
2. Read the entire file with Read (page until EOF; do not skim).
3. Turns start "── #13 assistant 8fa93966 …"; calls are "▸k Tool: input → result". Fetch a call's full output only when relevant: ${q(bin)} session show ${q(session)} <turn>.<k> (no '#' on turn numbers; --grep '<regex>' -C 2 or --lines a-b for long results).

Prefer user turns for intent/decisions and tool output for outcomes. Never guess outside your chunk.`

phase('Read')
log(`${plan.chunks.length} chunks of ${session} (${readModel}/${readEffort} → ${answerModel}/${answerEffort})`)
const notes = await parallel(
  plan.chunks.map(c => () =>
    agent(readPrompt(c), { label: `chunk ${c.i}/${c.of} #${c.first_turn}–#${c.last_turn}`, phase: 'Read', schema: NOTES, model: readModel, effort: readEffort }),
  ),
)
const missing = plan.chunks.filter((_, i) => !notes[i]).map(c => `chunk ${c.i} (#${c.first_turn}–#${c.last_turn}, ${c.from} → ${c.to})`)
if (missing.length) log(`no notes from: ${missing.join('; ')}`)
if (missing.length === plan.chunks.length) throw new Error('no reader returned notes')

const packed = plan.chunks
  .map((c, i) => {
    const n = notes[i]
    const head = `## Chunk ${c.i}/${c.of}: turns #${c.first_turn}–#${c.last_turn}`
    if (!n) return `${head}\n(no notes: reader failed)`
    const evidence = n.evidence.map(e => `- ${e.claim} [${e.where}]${e.quote ? `\n  > ${e.quote}` : ''}`).join('\n') || '(none)'
    const artifacts = n.artifacts.map(a => `- ${a}`).join('\n') || '(none)'
    const open = n.open.map(o => `- ${o}`).join('\n') || '(none)'
    return `${head}\nDigest: ${n.digest}\n\nEvidence:\n${evidence}\n\nArtifacts:\n${artifacts}\n\nOpen:\n${open}`
  })
  .join('\n\n')

phase('Answer')
const result = await agent(
  `Merge these chronological chunk notes from a ${cli} session${plan.title ? ` ("${plan.title}")` : ''} to answer the question.

Question: ${ask}

Write ${answerFile} with Write using "## Answer" (complete, citing turns like [412] or [8fa93966.4]), "## Evidence" (key claims first, with addresses), and "## Gaps". Return file, summary, and gaps.

Rules: use only the notes; keep paths/commands/errors/ids verbatim; later chunks supersede earlier ones (note reversals and resolved "open" items); list contradictions, failed chunks, and unanswered parts under Gaps. Resolve material conflicts or delegated "[→ <addr>]" items directly with ${q(bin)} session show ${q(session)} <turn or turn.k>, ${q(bin)} session find ${q(session)} '<regex>' (add --tree to include children), or ${q(bin)} session read <addr> (no '#' on turn numbers).

${packed}`,
  { label: 'answer', phase: 'Answer', schema: ANSWER, model: answerModel, effort: answerEffort },
)

return { ...result, missing }
