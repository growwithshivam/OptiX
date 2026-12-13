-- What the person said they are when signing up. Null until they say; they can change it in Account.
ALTER TABLE auth_identities ADD COLUMN account_type text
    CHECK (account_type IN ('business', 'agency', 'freelancer', 'local'));
