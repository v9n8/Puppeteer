-- Why the last connection test of a server failed (commands::vps_ssh_diagnosis): a code the UI
-- explains (dns, refused, timeout, auth, host_key_changed, key_unreadable, passphrase,
-- agent_unavailable, ssh_missing, unknown) and the redacted end of ssh's stderr (at most 2048
-- bytes). NULL after a test that passed, after an edit that points the server elsewhere, and on
-- rows tested before these columns existed. Operational data: not in the settings backup.
-- ADD COLUMN only, so existing rows keep every value.
ALTER TABLE servers ADD COLUMN last_error_code TEXT;
ALTER TABLE servers ADD COLUMN last_error_detail TEXT;
