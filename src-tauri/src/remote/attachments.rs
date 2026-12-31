//! Image attachments on a Controller turn (`start_run`, resume, `send_chat_message`).
//!
//! Both engines receive every attachment as an image, so anything else (a PDF, a zip
//! with a made-up `mime`) would break the turn and stay in the run log as a junk image.
//! The Host therefore takes only the image types the engines accept, within the same
//! 10 MiB per image the desktop and the phone apply. One bad attachment refuses the
//! whole command with its own wire reason (`too_large`, `bad_mime`, `too_many_images`)
//! so the phone can say what to fix; the log gets the same reason, never the file name
//! or contents.

use crate::commands::runs::ImageAttachment;
use crate::remote::command::RejectReason;
use crate::remote::handler::{command_ack, reject, HandlerCtx};
use crate::remote::protocol::{CmdPayload, ImageAttachmentWire};

/// Media types both engines accept as an image.
pub const IMAGE_MEDIA_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
/// Per image, decoded: matches the desktop composer and the phone.
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_IMAGES: usize = 20;
/// Whole turn, decoded. The relay already caps a message at 32 MiB (about 24 MiB of
/// images once base64-encoded); this holds even when a relay is set up larger.
pub const MAX_TOTAL_BYTES: usize = 24 * 1024 * 1024;

fn media_type(a: &ImageAttachmentWire) -> String {
    a.mime.trim().to_ascii_lowercase()
}

/// Decoded size from the base64 length, without decoding.
fn decoded_len(data_base64: &str) -> usize {
    let data = data_base64.trim_end();
    let padding = data.bytes().rev().take_while(|b| *b == b'=').count().min(2);
    (data.len() / 4 * 3 + data.len() % 4 * 3 / 4).saturating_sub(padding)
}

/// Whether every attachment is an allowed image within the limits. The count is
/// checked first, then each attachment in order; the first failure wins.
pub fn check(attachments: &Option<Vec<ImageAttachmentWire>>) -> Result<(), RejectReason> {
    let list = attachments.as_deref().unwrap_or(&[]);
    if list.len() > MAX_IMAGES {
        return Err(RejectReason::TooManyImages);
    }
    let mut total = 0usize;
    for a in list {
        if !IMAGE_MEDIA_TYPES.contains(&media_type(a).as_str()) {
            return Err(RejectReason::BadMime);
        }
        let size = decoded_len(&a.data_base64);
        total = total.saturating_add(size);
        if size > MAX_IMAGE_BYTES || total > MAX_TOTAL_BYTES {
            return Err(RejectReason::TooLarge);
        }
    }
    Ok(())
}

/// Convert checked wire attachments into the internal [`ImageAttachment`], with the
/// media type in its canonical lower-case form.
pub fn convert(attachments: &Option<Vec<ImageAttachmentWire>>) -> Vec<ImageAttachment> {
    attachments
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|a| ImageAttachment { media_type: media_type(a), data: a.data_base64.clone() })
        .collect()
}

/// Refuse the command (audit `rejected` + ack, both with [`check`]'s reason) when its
/// attachments fail [`check`]. Returns whether it was refused; call it before anything
/// touches a run.
pub(super) async fn rejected(ctx: &HandlerCtx, cmd: &CmdPayload, action: &str) -> bool {
    let Err(why) = check(&cmd.attachments) else { return false };
    tracing::info!(event = "remote_attachments_rejected", action, reason = why.as_str());
    reject(ctx, action, cmd.run_id.as_deref(), why).await;
    command_ack(ctx, cmd, false, Some(why.as_str())).await;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: usize = 1024 * 1024;

    /// A wire attachment whose base64 decodes to exactly `bytes` bytes.
    fn image(mime: &str, bytes: usize) -> ImageAttachmentWire {
        let mut data = "A".repeat(bytes / 3 * 4);
        data.push_str(match bytes % 3 {
            1 => "AA==",
            2 => "AAA=",
            _ => "",
        });
        ImageAttachmentWire { name: "x".into(), mime: mime.into(), data_base64: data }
    }

    fn some(list: Vec<ImageAttachmentWire>) -> Option<Vec<ImageAttachmentWire>> {
        Some(list)
    }

    #[test]
    fn decoded_len_follows_base64_padding() {
        assert_eq!(decoded_len(""), 0);
        assert_eq!(decoded_len("AA=="), 1);
        assert_eq!(decoded_len("AAA="), 2);
        assert_eq!(decoded_len("AAAA"), 3);
        assert_eq!(decoded_len("AAAAAA"), 4, "unpadded");
        for n in [0, 1, 2, 3, 10, 11] {
            assert_eq!(decoded_len(&image("image/png", n).data_base64), n);
        }
    }

    #[test]
    fn no_attachments_and_allowed_images_pass() {
        assert_eq!(check(&None), Ok(()));
        assert_eq!(check(&some(vec![])), Ok(()));
        let all = IMAGE_MEDIA_TYPES.iter().map(|m| image(m, 10)).collect();
        assert_eq!(check(&some(all)), Ok(()));
        let upper = some(vec![image("IMAGE/PNG ", 10)]);
        assert_eq!(check(&upper), Ok(()));
        assert_eq!(convert(&upper)[0].media_type, "image/png");
    }

    #[test]
    fn other_types_are_refused() {
        for mime in ["application/pdf", "image/svg+xml", "text/html", "", "application/octet-stream"] {
            let list = some(vec![image("image/png", 10), image(mime, 10)]);
            assert_eq!(check(&list), Err(RejectReason::BadMime), "{mime:?}");
        }
    }

    #[test]
    fn one_image_over_ten_mib_is_refused() {
        assert_eq!(check(&some(vec![image("image/png", MAX_IMAGE_BYTES)])), Ok(()));
        assert_eq!(check(&some(vec![image("image/png", MAX_IMAGE_BYTES + 1)])), Err(RejectReason::TooLarge));
    }

    #[test]
    fn an_eleven_mib_image_is_too_large() {
        let err = check(&some(vec![image("image/png", 11 * MIB)])).unwrap_err();
        assert_eq!(err, RejectReason::TooLarge);
        assert_eq!(err.as_str(), "too_large");
    }

    #[test]
    fn more_than_twenty_images_are_refused() {
        assert_eq!(check(&some((0..MAX_IMAGES).map(|_| image("image/gif", 10)).collect())), Ok(()));
        let many = (0..=MAX_IMAGES).map(|_| image("image/gif", 10)).collect();
        assert_eq!(check(&some(many)), Err(RejectReason::TooManyImages));
    }

    #[test]
    fn the_turn_total_is_capped() {
        assert_eq!(check(&some(vec![image("image/jpeg", 9 * MIB); 2])), Ok(()));
        assert_eq!(check(&some(vec![image("image/jpeg", 9 * MIB); 3])), Err(RejectReason::TooLarge));
        // The total branch on its own: every image is under the per-image cap.
        assert_eq!(check(&some(vec![image("image/jpeg", 8 * MIB); 3])), Ok(()));
        let mut over = vec![image("image/jpeg", 8 * MIB); 2];
        over.push(image("image/jpeg", 8 * MIB + 1));
        assert_eq!(check(&some(over)), Err(RejectReason::TooLarge));
    }

    #[test]
    fn refusals_use_their_own_wire_reasons() {
        let reason = |list| check(&some(list)).unwrap_err().as_str();
        assert_eq!(reason(vec![image("application/pdf", 10)]), "bad_mime");
        assert_eq!(reason((0..=MAX_IMAGES).map(|_| image("image/png", 10)).collect()), "too_many_images");
        assert_eq!(reason(vec![image("image/jpeg", 9 * MIB); 3]), "too_large");
    }

    #[test]
    fn the_count_is_checked_first_then_the_first_bad_attachment_wins() {
        let mut many: Vec<_> = (0..MAX_IMAGES).map(|_| image("image/png", 10)).collect();
        many.push(image("application/pdf", 10));
        assert_eq!(check(&some(many)), Err(RejectReason::TooManyImages));
        let pdf_first = some(vec![image("application/pdf", 10), image("image/png", 11 * MIB)]);
        assert_eq!(check(&pdf_first), Err(RejectReason::BadMime));
        let big_first = some(vec![image("image/png", 11 * MIB), image("application/pdf", 10)]);
        assert_eq!(check(&big_first), Err(RejectReason::TooLarge));
    }
}
