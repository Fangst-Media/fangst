-- API keys are only ever matched, never shown again, so the encrypted copy goes. A stolen
-- database and master key together no longer give the keys themselves.
ALTER TABLE api_keys DROP COLUMN sealed;
