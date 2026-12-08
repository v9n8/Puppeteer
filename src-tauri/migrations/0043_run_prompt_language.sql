-- The app language a session's prompt last carried (UX-134): in its first prompt, or in a
-- <language> block put before a later message (`runs::language_prompt`). 'en' | 'vi'.
-- NULL = none yet: a session from before it gets the block once, on its next resume.
ALTER TABLE runs ADD COLUMN prompt_language TEXT;
