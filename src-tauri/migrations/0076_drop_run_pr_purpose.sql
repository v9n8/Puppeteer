-- The PR inbox reading guide (TU-13) is removed from the app, so nothing reads or
-- writes why a review_pr run was opened (0069) any more. The feature never shipped
-- in a release, so the column and its prompt setting are dropped outright; an old
-- guide run stays as a plain PR review.
--
-- No index, trigger, view or constraint names this column, so SQLite can drop it.
ALTER TABLE runs DROP COLUMN pr_purpose;

DELETE FROM settings WHERE key = 'pr_inbox.guide_prompt';
