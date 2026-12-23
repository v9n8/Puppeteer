//! Work fields of a secret note (NT): deadline, priority and status, set
//! without Reveal, and its public deadline reminder flag. They are sealed with
//! the title and content (`NotePlain`), so a change opens and re-seals the note
//! here; the content never leaves.

use super::{current_note, meta, now, open_note, seal_note, Key, NotePlain, SealedNote, SecretNoteMeta, VaultData};
use crate::note_work::NoteWorkPatch;

/// Apply `patch` (absent = keep, null = clear) to note `id` of the current
/// vault. A refused value changes nothing; an empty patch neither re-seals
/// nor bumps `updated_at`, like `set_note_fields` for a regular note.
pub fn set_fields(data: &mut VaultData, dek: &Key, id: &str, patch: &NoteWorkPatch) -> Result<SecretNoteMeta, String> {
    let note = current_note(data, id)?.clone();
    let mut plain = open_note(dek, id, &note)?;
    if patch.is_empty() {
        return Ok(meta(id, &note, &plain));
    }
    plain.work = plain.work.apply(patch)?;
    reseal(data, dek, id, note, &plain)
}

/// Turn note `id`'s public deadline reminder on or off. The same value neither
/// re-seals nor bumps `updated_at`; a change does, so a backup import's
/// newer-wins merge carries it.
pub fn set_public_reminder(data: &mut VaultData, dek: &Key, id: &str, on: bool) -> Result<SecretNoteMeta, String> {
    let note = current_note(data, id)?.clone();
    let mut plain = open_note(dek, id, &note)?;
    if plain.public_reminder == on {
        return Ok(meta(id, &note, &plain));
    }
    plain.public_reminder = on;
    reseal(data, dek, id, note, &plain)
}

/// Seal `plain` as note `id` again, as an edit (`updated_at` bumped).
fn reseal(data: &mut VaultData, dek: &Key, id: &str, mut note: SealedNote, plain: &NotePlain) -> Result<SecretNoteMeta, String> {
    let (nonce, ciphertext) = seal_note(dek, &note.vault_id, id, plain)?;
    note.nonce = nonce;
    note.ciphertext = ciphertext;
    note.updated_at = now();
    let out = meta(id, &note, plain);
    data.notes.insert(id.into(), note);
    Ok(out)
}
