-- dialect: sqlite
CREATE TABLE "analytics_retention" (
	"id" INTEGER NOT NULL,
	"expired_through" TEXT,
	CONSTRAINT "analytics_retention_pkey" PRIMARY KEY ("id")
) STRICT;

INSERT INTO "analytics_retention" ("id") VALUES (1);
