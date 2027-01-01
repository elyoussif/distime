DEFINE TABLE OVERWRITE distime_interaction_receipts SCHEMAFULL;
DEFINE FIELD OVERWRITE system ON distime_interaction_receipts TYPE string;
DEFINE FIELD OVERWRITE state_token ON distime_interaction_receipts TYPE string;
DEFINE FIELD OVERWRITE kind ON distime_interaction_receipts TYPE string;
DEFINE FIELD OVERWRITE created_at ON distime_interaction_receipts TYPE datetime;
DEFINE FIELD OVERWRITE expires_at ON distime_interaction_receipts TYPE datetime;
DEFINE INDEX OVERWRITE distime_interaction_receipts_expiry ON distime_interaction_receipts FIELDS expires_at;
