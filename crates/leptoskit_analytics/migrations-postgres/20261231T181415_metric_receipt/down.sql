-- dialect: postgres
-- loses data: server receipt times are discarded, metric windows are preserved.
DROP INDEX "apm_windows_received_at_idx";

ALTER TABLE "apm_windows" DROP COLUMN "received_at";
