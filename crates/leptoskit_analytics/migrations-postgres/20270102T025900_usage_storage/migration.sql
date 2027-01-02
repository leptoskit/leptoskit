-- dialect: postgres
ALTER TABLE "analytics_retention" ADD COLUMN "usage_bytes" bigint;
COMMENT ON COLUMN "analytics_retention"."usage_bytes" IS 'Managed usage bytes. Null until the first measurement.';
