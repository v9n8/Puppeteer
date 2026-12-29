// One codex request_user_input question in the shape of Claude's AskUserQuestion,
// plus codex's own flags: `isSecret` (the modal hides what is typed) and
// `isOther` (false: no free-text "Other" field).
export function modalQuestion(q, question) {
  return {
    header: String(q.header || ''),
    question,
    multiSelect: false,
    options: (Array.isArray(q.options) ? q.options : [])
      .map((o) => ({ label: String(o?.label ?? ''), description: String(o?.description ?? '') }))
      .filter((o) => o.label),
    isSecret: q.isSecret === true,
    isOther: q.isOther !== false,
  }
}
