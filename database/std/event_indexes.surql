DEFINE INDEX OVERWRITE distime_event_deliveries_due ON distime_event_deliveries FIELDS state, available_at;
DEFINE INDEX OVERWRITE distime_event_deliveries_lease ON distime_event_deliveries FIELDS state, lease_until;
DEFINE INDEX OVERWRITE distime_event_deliveries_owner ON distime_event_deliveries FIELDS system, event;
// Scheduled job fields are migrated in std::effects; build their indexes only after that migration commits.
DEFINE INDEX OVERWRITE distime_scheduled_due ON distime_scheduled FIELDS state, available_at, lease_until;
DEFINE INDEX OVERWRITE distime_scheduled_owner ON distime_scheduled FIELDS system, job;
