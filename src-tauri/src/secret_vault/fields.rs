//! Work fields of a secret note (NT): deadline, priority and status, set
//! without Reveal. They are sealed with the title and content (`NotePlain`),
//! so a change opens and re-seals the note here; the content never leaves.

use super::{current_note, meta, now, open_note, seal_note, Key, SecretNoteMeta, VaultData};
use crate::note_work::NoteWorkPatch;

/// Apply `patch` (absent = keep, null = clear) to note `id` of the current
/// vault. A refused value changes nothing; an empty patch neither re-seals
/// nor bumps `updated_at`, like `set_note_fields` for a regular note.
pub fn set_fields(data: &mut VaultData, dek: &Key, id: &str, patch: &NoteWorkPatch) -> Result<SecretNoteMeta, String> {
    let mut note = current_note(data, id)?.clone();
    let mut plain = open_note(dek, id, &note)?;
    if patch.is_empty() {
        return Ok(meta(id, &note, &plain));
    }
    plain.work = plain.work.apply(patch)?;
    let (nonce, ciphertext) = seal_note(dek, &note.vault_id, id, &plain)?;
    note.nonce = nonce;
    note.ciphertext = ciphertext;
    note.updated_at = now();
    let out = meta(id, &note, &plain);
    data.notes.insert(id.into(), note);
    Ok(out)
}
