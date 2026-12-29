// A fork or rewind of a session of tens of MB reads its whole transcript; on an
// async worker that read stalls every task queued behind it. Check in the source
// that each read of resume.rs runs inside the `spawn_blocking` call of its statement.
#[test]
fn resume_reads_transcripts_on_the_blocking_pool() {
    let resume = include_str!("resume.rs").replace("\r\n", "\n");
    let reads: Vec<usize> = resume.match_indices("fs::read(").map(|(i, _)| i).collect();
    assert!(reads.len() >= 2, "the rewind and fork reads are gone: update this guard");
    for at in reads {
        let line = resume[..at].matches('\n').count() + 1;
        let start = resume[..at].rfind("spawn_blocking(").unwrap_or_else(|| panic!("resume.rs:{line} reads on the async worker"));
        assert!(!resume[start..at].contains(';'), "resume.rs:{line} reads outside its spawn_blocking call");
    }
}
