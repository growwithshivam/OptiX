-- Sign-up offers "Creator" too. Only the list gets longer, so an older build still runs on this.
ALTER TABLE auth_identities DROP CONSTRAINT auth_identities_account_type_check;
ALTER TABLE auth_identities ADD CONSTRAINT auth_identities_account_type_check
    CHECK (account_type IN ('creator', 'business', 'agency', 'freelancer', 'local'));
