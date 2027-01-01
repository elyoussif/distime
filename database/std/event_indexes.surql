DEFINE INDEX OVERWRITE distime_event_deliveries_due ON distime_event_deliveries FIELDS state, available_at;
DEFINE INDEX OVERWRITE distime_event_deliveries_lease ON distime_event_deliveries FIELDS state, lease_until;
DEFINE INDEX OVERWRITE distime_event_deliveries_owner ON distime_event_deliveries FIELDS system, event;
