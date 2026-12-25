//! A transcript frame shed under congestion leaves a silent hole on the
//! Controller. [`ShedGap`] remembers the drop so the forward loop can send one
//! `stream_gap:shed` notice once the link drains; the Controller then backfills
//! with `request_history` exactly as it does after a bus lag.

use crate::remote::forwarder::{seal_stream, SeqCounter};
use crate::remote::outbound::OutboundTx;
use crate::remote::protocol::StreamPayload;
use crate::remote::room_session::RoomSession;
use std::time::Duration;

/// How often a pending notice re-checks the queue when no event wakes the loop.
const RECHECK: Duration = Duration::from_millis(250);

/// Whether a shed transcript frame still owes the Controller a gap notice.
#[derive(Default)]
pub struct ShedGap {
    pending: bool,
}

impl ShedGap {
    /// Record the outcome of an `offer`: `false` means the frame was shed.
    pub fn noted(&mut self, queued: bool) {
        if !queued {
            self.pending = true;
        }
    }

    /// `true` once per congestion episode, after it ends. `jammed` stays true
    /// until the queue has really drained ([`OutboundTx::drained`]), so a queue
    /// hovering at the shedding mark is one episode, not one per freed slot.
    /// Sent earlier, the notice would sit behind the jam the Controller is about
    /// to backfill.
    pub fn due(&mut self, jammed: bool) -> bool {
        let due = self.pending && !jammed;
        if due {
            self.pending = false;
        }
        due
    }

    /// A notice is owed (the loop re-checks the queue on a timer).
    pub fn pending(&self) -> bool {
        self.pending
    }
}

/// Wakes the forward loop while a notice is owed, so it goes out even when the
/// bus stays quiet after the jam. Parks forever when nothing is owed.
pub(crate) async fn recheck(armed: bool) {
    if armed {
        tokio::time::sleep(RECHECK).await
    } else {
        std::future::pending::<()>().await
    }
}

/// Send the `stream_gap:shed` notice on the path that never sheds. `Err(())`
/// means the room/writer is gone.
pub(crate) fn notify(
    session: &RoomSession,
    room_id: &str,
    out: &OutboundTx,
    seq: &SeqCounter,
) -> Result<(), ()> {
    let payload = StreamPayload::Notice {
        run_id: None,
        text: "stream_gap:shed".to_string(),
    };
    match seal_stream(session, room_id, &payload, seq.next()) {
        Some(env) => out.send(env),
        // A payload that cannot be sealed is dropped, not fatal.
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::bus::{RemoteBus, RemoteRunEvent};
    use crate::remote::forwarder::{forward_loop, ForwardScope};
    use crate::remote::outbound::{self, OutboundRx, OUTBOUND_HIGH_WATER};
    use crate::remote::protocol::{Envelope, FrameType};
    use remote_e2e::SessionV2;
    use std::sync::Arc;
    use tokio::task::JoinHandle;
    use tokio::time::timeout;

    #[test]
    fn a_shed_owes_one_notice_after_the_jam() {
        let mut gap = ShedGap::default();
        gap.noted(true);
        assert!(!gap.pending(), "a queued frame owes nothing");
        assert!(!gap.due(false));

        for _ in 0..3 {
            gap.noted(false);
        }
        assert!(!gap.due(true), "no notice while still congested");
        assert!(gap.due(false), "one notice once drained");
        assert!(!gap.due(false), "only one per episode");
        assert!(!gap.pending());

        gap.noted(false);
        assert!(gap.due(false), "the next shed owes a new notice");
    }

    /// A forward loop on a link already jammed at the shedding mark, after the
    /// first transcript frame was shed.
    async fn jammed_loop() -> (SessionV2, RemoteBus, OutboundTx, OutboundRx, JoinHandle<()>) {
        let (session, ctrl) = RoomSession::test_pair();
        let bus = RemoteBus::new();
        let (tx, rx) = outbound::channel();
        for i in 0..OUTBOUND_HIGH_WATER as u64 {
            tx.send(Envelope::data(FrameType::Stream, "rm_1", "Y2lwaGVy".into(), i))
                .unwrap();
        }
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        let scope = ForwardScope {
            subscriptions: Arc::new(tokio::sync::Mutex::new(Default::default())),
            initial_run_id: "r_linked".to_string(),
            multi_run: false,
            batch_output: false,
            registry: crate::runs::new_registry(),
        };
        let task = tokio::spawn(forward_loop(
            bus.clone(),
            session,
            "rm_1".to_string(),
            tx.clone(),
            Arc::new(SeqCounter::default()),
            db,
            scope,
        ));
        // The loop subscribes once it runs: publish until a frame is shed.
        timeout(Duration::from_secs(5), async {
            while tx.shed_count() == 0 {
                publish(&bus);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("a transcript frame is shed");
        (ctrl, bus, tx, rx, task)
    }

    fn publish(bus: &RemoteBus) {
        bus.publish(RemoteRunEvent::Event {
            run_id: "r_linked".into(),
            event: serde_json::json!({"type": "assistant"}),
        });
    }

    fn is_shed_notice(ctrl: &SessionV2, env: &Envelope) -> bool {
        // Fillers do not open.
        let Some(Ok(plain)) = env.cipher.as_deref().map(|c| ctrl.open(c)) else { return false };
        matches!(serde_json::from_slice(&plain), Ok(StreamPayload::Notice { text, .. }) if text == "stream_gap:shed")
    }

    #[tokio::test]
    async fn a_shed_transcript_frame_brings_one_stream_gap_after_drain() {
        let (ctrl, _bus, _tx, mut rx, task) = jammed_loop().await;
        // Drain the jam, then let the bus stay quiet.
        let mut notices = 0;
        while let Ok(Some(env)) = timeout(Duration::from_millis(1500), rx.recv()).await {
            notices += usize::from(is_shed_notice(&ctrl, &env));
        }
        task.abort();
        assert_eq!(notices, 1, "exactly one stream_gap:shed after the drain");
    }

    #[tokio::test]
    async fn a_queue_hovering_at_the_mark_owes_one_notice_after_a_real_drain() {
        let (ctrl, bus, tx, mut rx, task) = jammed_loop().await;
        // A slow link under a chatty run: each written frame frees one slot for
        // longer than a recheck, then the next event fills it again.
        for _ in 0..5 {
            rx.recv().await.expect("writer alive");
            tokio::time::sleep(RECHECK + Duration::from_millis(100)).await;
            publish(&bus);
            // Let the loop take the event before the writer frees the next slot.
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(tx.depth(), OUTBOUND_HIGH_WATER, "the freed slot is filled again");
        }
        // Everything queued while hovering: the freed slots carried no notice.
        let queued = tx.depth();
        let mut hovering = 0;
        for _ in 0..queued {
            hovering += usize::from(is_shed_notice(&ctrl, &rx.try_recv().expect("queued frame")));
        }
        assert_eq!(hovering, 0, "no notice while the queue hovers at the mark");

        let mut after = 0;
        while let Ok(Some(env)) = timeout(Duration::from_millis(1500), rx.recv()).await {
            after += usize::from(is_shed_notice(&ctrl, &env));
        }
        task.abort();
        assert_eq!(after, 1, "exactly one stream_gap:shed after the real drain");
    }
}
