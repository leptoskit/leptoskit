-- dialect: postgres
CREATE TABLE "analytics_retention" (
	"id" bigint NOT NULL,
	"expired_through" timestamptz,
	CONSTRAINT "analytics_retention_pkey" PRIMARY KEY ("id")
);

COMMENT ON TABLE "analytics_retention" IS 'Managed writers and cleanup coordinate on row 1 of each dedicated database.';

COMMENT ON COLUMN "analytics_retention"."expired_through" IS 'Latest committed receipt cutoff, inclusive. Null before the first sweep.';

INSERT INTO "analytics_retention" ("id") VALUES (1);
