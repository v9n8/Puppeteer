-- The Tasks feature (the todo list and its Focus board: day plans, reminders, AI
-- planning) is removed from the app. The product has no users yet, so there is no
-- data to keep or move: its tables and settings are dropped outright.
--
-- No trigger names these tables; their indexes go with them. `todo_runs` goes before
-- `todos`, whose rows it references.

DROP TABLE IF EXISTS todo_runs;
DROP TABLE IF EXISTS todo_notifications;
DROP TABLE IF EXISTS focus_day_plans;
DROP TABLE IF EXISTS todos;

-- Focus settings (`focus.*`, the per-machine calendar choice included) and the
-- switches of the removed features (the Gantt chart went just before).
DELETE FROM settings
 WHERE key LIKE 'focus.%'
    OR key IN (
       'feature.productivity.todos',
       'feature.productivity.focus',
       'feature.text_tools.selection.save_todo',
       'feature.code_hosting.gantt'
    );
