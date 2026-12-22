-- Why a `review_pr` run was opened (TU-13): NULL = a review of the PR, 'guide'
-- = a reading guide for it. A guide never counts as the PR's review, so the
-- inbox, the re-review flag and the review history read NULL rows only.
ALTER TABLE runs ADD COLUMN pr_purpose TEXT;
