-- Terraform provider packages the app trusts (RV-37). The agent can write a
-- project's `.terraform/providers` and its lock file, so neither proves that a
-- `hashicorp/*` binary is genuine. A package is trusted only when its
-- (address, version, os_arch, h1 digest of every file in the package dir) is
-- here: recorded after an `init` the broker ran created it, or after a person
-- approved a prompt that named it. Global, not per project; never pruned.
CREATE TABLE tf_provider_packages (
    address TEXT NOT NULL,
    version TEXT NOT NULL,
    os_arch TEXT NOT NULL,
    digest TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('init', 'approval')),
    created_at TEXT NOT NULL,
    PRIMARY KEY (address, version, os_arch, digest)
) WITHOUT ROWID;
