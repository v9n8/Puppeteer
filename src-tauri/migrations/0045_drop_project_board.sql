-- The per-project GitHub Project (V2) board link is removed from the app. Its only
-- readers were the Gantt chart and Focus AI, both gone (0044). The product has no
-- users yet, so the link and its field mappings are dropped outright.
--
-- No index, trigger, view or constraint names these columns, so SQLite can drop them.
ALTER TABLE projects DROP COLUMN github_project_board_url;
ALTER TABLE projects DROP COLUMN github_project_field_mappings;
