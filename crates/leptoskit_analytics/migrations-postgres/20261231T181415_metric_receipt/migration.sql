-- dialect: postgres
-- Old writers omit this column. Keep their rows until a managed sweep,
-- which treats unknown receipt times as expired. Never trust the device clock.
ALTER TABLE "apm_windows" ADD COLUMN "received_at" timestamptz;

CREATE INDEX "apm_windows_received_at_idx" ON "apm_windows" ("received_at");
