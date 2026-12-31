-- dialect: sqlite
-- loses data: drops the last managed cutoff. Deleted events cannot be restored.
DROP TABLE "analytics_retention";
