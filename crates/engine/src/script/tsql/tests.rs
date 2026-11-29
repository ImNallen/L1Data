
use super::*;
use crate::script::Change;

fn col(name: &str, type_name: &str) -> Column {
    Column { name: name.into(), type_name: type_name.into(), ..Default::default() }
}

fn table_named(name: &str) -> Table {
    Table {
        schema: "dbo".into(),
        name: name.into(),
        ansi_nulls: true,
        lock_escalation: "TABLE".into(),
        columns: vec![col("id", "int")],
        ..Default::default()
    }
}

fn index_on(name: &str, kind: u8, keys: &[&str]) -> Index {
    Index {
        name: name.into(),
        kind,
        unique: false,
        keys: keys.iter().map(|k| (k.to_string(), false)).collect(),
        include: vec![],
        order: vec![],
        filter: None,
        on_view: false,
        storage: Storage::default(),
        computed: false,
        unreadable_filter: false,
    }
}

fn property(name: &str, value: &str, path: &[(&str, &str)]) -> Property {
    Property {
        name: name.into(),
        value: Some(value.into()),
        base_type: Some("nvarchar".into()),
        levels: path.iter().map(|(k, n)| (k.to_string(), n.to_string())).collect(),
    }
}

const HEAD: &str = "SET ANSI_NULLS ON\nGO\nSET QUOTED_IDENTIFIER ON\nGO\n";

#[test]
fn a_table_carries_identity_computed_collation_defaults_keys_indexes_and_triggers() {
    let t = Table {
        columns: vec![
            Column { identity: Some(("100".into(), "5".into())), ..col("id", "int") },
            Column { collation: Some("Latin1_General_BIN2".into()), ..col("code", "nvarchar(20)") },
            Column { default: Some(("DF_tickets_qty".into(), "((1))".into())), ..col("qty", "int") },
            Column {
                nullable: true,
                computed: Some(Computed { definition: "([price]*[qty])".into(), persisted: true }),
                ..col("total", "decimal(21,2)")
            },
            Column { nullable: true, ..col("a]b", "[lab].[phone]") },
        ],
        keys: vec![
            Key {
                name: "PK_tickets".into(),
                primary: true,
                clustered: true,
                columns: vec![("id".into(), false)],
                storage: Storage::default(),
                computed: false,
            },
            Key {
                name: "UQ_code".into(),
                primary: false,
                clustered: false,
                columns: vec![("code".into(), true)],
                storage: Storage::default(),
                computed: false,
            },
        ],
        foreign_keys: vec![ForeignKey {
            name: "FK_owner".into(),
            columns: vec!["id".into(), "code".into()],
            ref_schema: "dbo".into(),
            ref_table: "owners".into(),
            ref_columns: vec!["id".into(), "code".into()],
            on_delete: "CASCADE".into(),
            on_update: "SET_NULL".into(),
            state: State::default(),
            after_indexes: false,
        }],
        checks: vec![Check { name: "CK_qty".into(), definition: Some("([qty]>(0))".into()), state: State::default() }],
        indexes: vec![Index { include: vec!["qty".into()], ..index_on("IX_code", 2, &["code"]) }],
        triggers: vec![Trigger::Text(Module {
            schema: "dbo".into(),
            name: "t".into(),
            definition: "CREATE TRIGGER dbo.t ON dbo.tickets AFTER UPDATE AS SELECT 1\n".into(),
            ansi_nulls: true,
            quoted_identifier: false,
            disabled_on: Some("[dbo].[tickets]".into()),
            order: vec![("First".into(), "UPDATE".into())],
            parent: Some(("dbo".into(), "tickets".into())),
            properties: vec![],
            privileges: vec![],
            omitted: vec![],
        })],
        ..table_named("tickets")
    };
    assert_eq!(
            table(&t),
            Ddl::complete(format!(
                "{HEAD}CREATE TABLE [dbo].[tickets] (
    [id] int IDENTITY(100,5) NOT NULL,
    [code] nvarchar(20) COLLATE Latin1_General_BIN2 NOT NULL,
    [qty] int NOT NULL CONSTRAINT [DF_tickets_qty] DEFAULT ((1)),
    [total] AS ([price]*[qty]) PERSISTED,
    [a]]b] [lab].[phone] NULL,
    CONSTRAINT [PK_tickets] PRIMARY KEY CLUSTERED ([id] ASC),
    CONSTRAINT [UQ_code] UNIQUE NONCLUSTERED ([code] DESC),
    CONSTRAINT [FK_owner] FOREIGN KEY ([id], [code]) REFERENCES [dbo].[owners] ([id], [code]) ON DELETE CASCADE ON UPDATE SET NULL,
    CONSTRAINT [CK_qty] CHECK ([qty]>(0))
);
GO

CREATE NONCLUSTERED INDEX [IX_code] ON [dbo].[tickets] ([code] ASC) INCLUDE ([qty]);
GO

SET ANSI_NULLS ON
GO
SET QUOTED_IDENTIFIER OFF
GO
CREATE TRIGGER dbo.t ON dbo.tickets AFTER UPDATE AS SELECT 1
GO
EXEC sys.sp_settriggerorder @triggername = N'[dbo].[t]', @order = N'First', @stmttype = N'UPDATE';
GO
DISABLE TRIGGER [dbo].[t] ON [dbo].[tickets];
GO
"
            ))
        );
}

#[test]
fn a_non_null_persisted_column_says_so() {
    let c = Column {
        name: "n".into(),
        computed: Some(Computed { definition: "([a]+(1))".into(), persisted: true }),
        ..Default::default()
    };
    assert_eq!(column(&c, "[dbo].[t]", &mut vec![]), "[n] AS ([a]+(1)) PERSISTED NOT NULL");
    let virtual_column = Column { computed: Some(Computed { definition: "([a])".into(), persisted: false }), ..c };
    assert_eq!(column(&virtual_column, "[dbo].[t]", &mut vec![]), "[n] AS ([a])");
}

#[test]
fn columns_keep_sparse_column_sets_masks_replication_identity_period_columns_and_rowguidcol() {
    let line = |c: Column| {
        let mut warnings = vec![];
        let text = column(&c, "[dbo].[t]", &mut warnings);
        assert!(warnings.is_empty(), "{warnings:?}");
        text
    };
    assert_eq!(line(Column { nullable: true, sparse: true, ..col("s", "int") }), "[s] int SPARSE NULL");
    assert_eq!(
        line(Column { nullable: true, column_set: true, ..col("cs", "xml") }),
        "[cs] xml COLUMN_SET FOR ALL_SPARSE_COLUMNS NULL"
    );
    assert_eq!(
        line(Column {
            nullable: true,
            collation: Some("Latin1_General_BIN2".into()),
            masked: Some("partial(1,\"x'x\",1)".into()),
            ..col("m", "nvarchar(100)")
        }),
        "[m] nvarchar(100) COLLATE Latin1_General_BIN2 MASKED WITH (FUNCTION = 'partial(1,\"x''x\",1)') NULL"
    );
    assert_eq!(
        line(Column { identity: Some(("1".into(), "1".into())), not_for_replication: true, ..col("id", "int") }),
        "[id] int IDENTITY(1,1) NOT FOR REPLICATION NOT NULL"
    );
    assert_eq!(
        line(Column { generated: 1, ..col("vf", "datetime2(7)") }),
        "[vf] datetime2(7) GENERATED ALWAYS AS ROW START NOT NULL"
    );
    assert_eq!(
        line(Column { generated: 2, hidden: true, ..col("vt", "datetime2(7)") }),
        "[vt] datetime2(7) GENERATED ALWAYS AS ROW END HIDDEN NOT NULL"
    );
    assert_eq!(
        line(Column {
            rowguidcol: true,
            default: Some(("DF_g".into(), "(newid())".into())),
            ..col("g", "uniqueidentifier")
        }),
        "[g] uniqueidentifier ROWGUIDCOL NOT NULL CONSTRAINT [DF_g] DEFAULT (newid())"
    );
}

#[test]
fn transaction_id_and_sequence_number_columns_replay_hidden() {
    let line =
        |generated: u8| column(&Column { generated, hidden: true, ..col("g", "bigint") }, "[dbo].[t]", &mut vec![]);
    assert_eq!(line(7), "[g] bigint GENERATED ALWAYS AS TRANSACTION_ID START HIDDEN NOT NULL");
    assert_eq!(line(10), "[g] bigint GENERATED ALWAYS AS SEQUENCE_NUMBER END HIDDEN NOT NULL");
}

#[test]
fn columns_warn_for_ansi_padding_off_filestream_always_encrypted_and_other_generated_kinds() {
    let mut warnings = vec![];
    column(
        &Column {
            ansi_padding_off: true,
            filestream: true,
            encrypted: true,
            generated: 11,
            ..col("c]x", "varbinary(max)")
        },
        "[dbo].[t]",
        &mut warnings,
    );
    assert_eq!(
        warnings,
        [
            "ANSI_PADDING OFF on [dbo].[t].[c]]x]",
            "FILESTREAM on [dbo].[t].[c]]x]",
            "Always Encrypted on [dbo].[t].[c]]x]",
            "GENERATED ALWAYS type 11 on [dbo].[t].[c]]x]"
        ]
    );
}

#[test]
fn a_computed_expression_or_default_this_login_cannot_read_warns() {
    let mut warnings = vec![];
    column(
        &Column { unreadable_computed: true, hidden_default: Some("DF_b".into()), ..col("b", "int") },
        "[dbo].[t]",
        &mut warnings,
    );
    assert_eq!(
        warnings,
        [
            "the computed expression of [dbo].[t].[b], which this login cannot read",
            "the default of [dbo].[t].[b], which this login cannot read"
        ]
    );
}

#[test]
fn a_check_or_index_filter_this_login_cannot_read_is_left_out_with_a_warning() {
    let t = Table {
        checks: vec![Check {
            name: "CK_hidden".into(),
            definition: None,
            state: State { disabled: true, ..State::default() },
        }],
        indexes: vec![Index { unreadable_filter: true, ..index_on("IX_hidden", 2, &["id"]) }],
        ..table_named("t")
    };
    let ddl = table(&t);
    assert_eq!(
        ddl.warnings,
        [
            "check constraint [CK_hidden] on [dbo].[t], whose definition this login cannot read",
            "filtered index [IX_hidden] on [dbo].[t], whose filter this login cannot read"
        ]
    );
    assert!(!ddl.text.contains("CK_hidden") && !ddl.text.contains("IX_hidden"), "{}", ddl.text);
}

#[test]
fn a_left_out_check_or_default_takes_its_extended_property_with_it() {
    let on = |constraint: &str| {
        property("MS_Description", constraint, &[("SCHEMA", "dbo"), ("TABLE", "t"), ("CONSTRAINT", constraint)])
    };
    let t = Table {
        columns: vec![col("id", "int"), Column { hidden_default: Some("DF_hidden".into()), ..col("n", "int") }],
        checks: vec![
            Check { name: "CK_hidden".into(), definition: None, state: State::default() },
            Check { name: "CK_kept".into(), definition: Some("([id]>(0))".into()), state: State::default() },
        ],
        properties: vec![on("CK_hidden"), on("DF_hidden"), on("CK_kept")],
        ..table_named("t")
    };
    let text = table(&t).text;
    assert!(text.contains("@level2name = N'CK_kept'"), "{text}");
    assert!(!text.contains("N'CK_hidden'") && !text.contains("N'DF_hidden'"), "{text}");
}

#[test]
fn privileges_and_classifications_this_login_may_not_see_warn() {
    let t = Table { omitted: vec![Omitted::UnseenPrivileges, Omitted::UnseenClassifications], ..table_named("t") };
    assert_eq!(
        table(&t).warnings,
        [
            "a complete privilege list for [dbo].[t], because this login lacks VIEW DEFINITION on the database",
            "every sensitivity classification on [dbo].[t], because this login lacks VIEW ANY SENSITIVITY CLASSIFICATION"
        ]
    );
    let m =
        Module { omitted: vec![Omitted::UnseenPrivileges], ..procedure("CREATE PROCEDURE dbo.newname AS SELECT 1") };
    assert_eq!(
        module(&m).warnings,
        ["a complete privilege list for [dbo].[newname], because this login lacks VIEW DEFINITION on the database"]
    );
}

#[test]
fn constraints_replay_disabled_untrusted_and_not_for_replication() {
    let check = |name: &str, state: State| Check { name: name.into(), definition: Some("([id]>(0))".into()), state };
    let fk = |name: &str, state: State| ForeignKey {
        name: name.into(),
        columns: vec!["id".into()],
        ref_schema: "dbo".into(),
        ref_table: "p".into(),
        ref_columns: vec!["id".into()],
        on_delete: "NO_ACTION".into(),
        on_update: "NO_ACTION".into(),
        state,
        after_indexes: false,
    };
    let t = Table {
        checks: vec![
            check("CK_off", State { disabled: true, untrusted: true, not_for_replication: false }),
            check("CK_untrusted", State { untrusted: true, ..State::default() }),
            check("CK_nfr", State { untrusted: true, not_for_replication: true, ..State::default() }),
        ],
        foreign_keys: vec![
            fk("FK_off", State { disabled: true, untrusted: true, not_for_replication: true }),
            fk("FK_untrusted", State { untrusted: true, ..State::default() }),
        ],
        ..table_named("c")
    };
    assert_eq!(
        table(&t),
        Ddl::complete(format!(
            "{HEAD}CREATE TABLE [dbo].[c] (
    [id] int NOT NULL,
    CONSTRAINT [FK_off] FOREIGN KEY ([id]) REFERENCES [dbo].[p] ([id]) NOT FOR REPLICATION,
    CONSTRAINT [FK_untrusted] FOREIGN KEY ([id]) REFERENCES [dbo].[p] ([id]),
    CONSTRAINT [CK_off] CHECK ([id]>(0)),
    CONSTRAINT [CK_untrusted] CHECK ([id]>(0)),
    CONSTRAINT [CK_nfr] CHECK NOT FOR REPLICATION ([id]>(0))
);
GO

ALTER TABLE [dbo].[c] NOCHECK CONSTRAINT [FK_off];
ALTER TABLE [dbo].[c] NOCHECK CONSTRAINT [FK_untrusted];
ALTER TABLE [dbo].[c] WITH NOCHECK CHECK CONSTRAINT [FK_untrusted];
ALTER TABLE [dbo].[c] NOCHECK CONSTRAINT [CK_off];
ALTER TABLE [dbo].[c] NOCHECK CONSTRAINT [CK_untrusted];
ALTER TABLE [dbo].[c] WITH NOCHECK CHECK CONSTRAINT [CK_untrusted];
GO
"
        ))
    );
}

#[test]
fn a_foreign_key_to_its_own_tables_unique_index_follows_the_index_with_its_state() {
    let t = Table {
        columns: vec![col("id", "int"), Column { nullable: true, ..col("parent", "int") }],
        foreign_keys: vec![ForeignKey {
            name: "FK_tree".into(),
            columns: vec!["parent".into()],
            ref_schema: "dbo".into(),
            ref_table: "tree".into(),
            ref_columns: vec!["id".into()],
            on_delete: "NO_ACTION".into(),
            on_update: "NO_ACTION".into(),
            state: State { disabled: true, untrusted: true, not_for_replication: false },
            after_indexes: true,
        }],
        indexes: vec![Index { unique: true, ..index_on("UX_tree", 2, &["id"]) }],
        ..table_named("tree")
    };
    assert_eq!(
        table(&t),
        Ddl::complete(format!(
            "{HEAD}CREATE TABLE [dbo].[tree] (
    [id] int NOT NULL,
    [parent] int NULL
);
GO

CREATE UNIQUE NONCLUSTERED INDEX [UX_tree] ON [dbo].[tree] ([id] ASC);
GO

ALTER TABLE [dbo].[tree] ADD CONSTRAINT [FK_tree] FOREIGN KEY ([parent]) REFERENCES [dbo].[tree] ([id]);
ALTER TABLE [dbo].[tree] NOCHECK CONSTRAINT [FK_tree];
GO
"
        ))
    );
}

#[test]
fn keys_and_heaps_keep_their_options_compression_and_lock_escalation_and_disabled_keys_disable_last() {
    let options = Storage {
        fill_factor: 80,
        pad_index: true,
        ignore_dup_key: true,
        no_recompute: true,
        deny_row_locks: true,
        deny_page_locks: true,
        sequential_key: true,
        compression: Some("PAGE".into()),
        xml_compression: true,
        ..Storage::default()
    };
    let t = Table {
        keys: vec![
            Key {
                name: "PK_h".into(),
                primary: true,
                clustered: false,
                columns: vec![("id".into(), false)],
                storage: Storage { fill_factor: 80, ..Storage::default() },
                computed: false,
            },
            Key {
                name: "UQ_h".into(),
                primary: false,
                clustered: false,
                columns: vec![("id".into(), false)],
                storage: Storage { disabled: true, ..options },
                computed: false,
            },
        ],
        heap: Some(Storage { compression: Some("PAGE".into()), ..Storage::default() }),
        lock_escalation: "DISABLE".into(),
        ..table_named("h")
    };
    assert_eq!(
            table(&t),
            Ddl::complete(format!(
                "{HEAD}CREATE TABLE [dbo].[h] (
    [id] int NOT NULL,
    CONSTRAINT [PK_h] PRIMARY KEY NONCLUSTERED ([id] ASC) WITH (FILLFACTOR = 80),
    CONSTRAINT [UQ_h] UNIQUE NONCLUSTERED ([id] ASC) WITH (PAD_INDEX = ON, IGNORE_DUP_KEY = ON, STATISTICS_NORECOMPUTE = ON, FILLFACTOR = 80, ALLOW_ROW_LOCKS = OFF, ALLOW_PAGE_LOCKS = OFF, OPTIMIZE_FOR_SEQUENTIAL_KEY = ON, DATA_COMPRESSION = PAGE, XML_COMPRESSION = ON)
) WITH (DATA_COMPRESSION = PAGE);
GO

ALTER TABLE [dbo].[h] SET (LOCK_ESCALATION = DISABLE);
GO

ALTER INDEX [UQ_h] ON [dbo].[h] DISABLE;
GO
"
            ))
        );
}

#[test]
fn bound_defaults_and_rules_replay_after_the_table_or_warn_when_hidden() {
    let object = |name: &str| Some(Bound::Object { schema: "dbo".into(), name: name.into() });
    let t = Table {
        columns: vec![
            Column { bound_default: object("d_zero"), bound_rule: object("r'pos"), ..col("q ü", "int") },
            Column { bound_default: Some(Bound::Hidden), bound_rule: Some(Bound::Hidden), ..col("h", "int") },
        ],
        ..table_named("b]t")
    };
    let ddl = table(&t);
    assert!(
        ddl.text.ends_with(
            "GO

EXEC sys.sp_bindefault @defname = N'[dbo].[d_zero]', @objname = N'[dbo].[b]]t].[q ü]';
EXEC sys.sp_bindrule @rulename = N'[dbo].[r''pos]', @objname = N'[dbo].[b]]t].[q ü]';
GO
"
        ),
        "{}",
        ddl.text
    );
    assert_eq!(
        ddl.warnings,
        [
            "the default bound to [dbo].[b]]t].[h], which this login cannot see",
            "the rule bound to [dbo].[b]]t].[h], which this login cannot see"
        ]
    );
}

#[test]
fn user_statistics_replay_after_the_indexes_and_warn_for_what_cannot_replay() {
    let stats = |name: &str| Statistics { name: name.into(), columns: vec!["id".into()], ..Statistics::default() };
    let t = Table {
        indexes: vec![index_on("IX", 2, &["id"])],
        statistics: vec![
            Statistics {
                columns: vec!["id".into(), "a]b".into()],
                filter: Some("([id]>(0))".into()),
                no_recompute: true,
                auto_drop: true,
                ..stats("st ü")
            },
            Statistics { incremental: true, persisted_sample: true, ..stats("st_inc") },
            Statistics { unreadable_filter: true, ..stats("st_hidden") },
        ],
        ..table_named("t")
    };
    let ddl = table(&t);
    assert!(
        ddl.text.ends_with(
            "CREATE NONCLUSTERED INDEX [IX] ON [dbo].[t] ([id] ASC);
GO

CREATE STATISTICS [st ü] ON [dbo].[t] ([id], [a]]b]) WHERE ([id]>(0)) WITH NORECOMPUTE, AUTO_DROP = ON;
CREATE STATISTICS [st_inc] ON [dbo].[t] ([id]);
GO
"
        ),
        "{}",
        ddl.text
    );
    assert_eq!(
        ddl.warnings,
        [
            "INCREMENTAL for statistics [st_inc] on [dbo].[t]",
            "PERSIST_SAMPLE_PERCENT for statistics [st_inc] on [dbo].[t]",
            "filtered statistics [st_hidden] on [dbo].[t], whose filter this login cannot read"
        ]
    );
}

#[test]
fn table_options_and_change_tracking_replay_after_the_table() {
    let t = Table {
        text_in_row: Some(500),
        large_values_out_of_row: true,
        change_tracking: Some(true),
        lock_escalation: "AUTO".into(),
        ..table_named("o]x")
    };
    assert!(
            table(&t).text.ends_with(
                "GO

EXEC sys.sp_tableoption @TableNamePattern = N'[dbo].[o]]x]', @OptionName = N'text in row', @OptionValue = N'500';
EXEC sys.sp_tableoption @TableNamePattern = N'[dbo].[o]]x]', @OptionName = N'large value types out of row', @OptionValue = N'1';
IF EXISTS (SELECT 1 FROM sys.change_tracking_databases WHERE database_id = DB_ID())
    ALTER TABLE [dbo].[o]]x] ENABLE CHANGE_TRACKING WITH (TRACK_COLUMNS_UPDATED = ON);
ELSE
    PRINT N'Change tracking on [dbo].[o]]x] was not enabled, because the database has change tracking off.';
ALTER TABLE [dbo].[o]]x] SET (LOCK_ESCALATION = AUTO);
GO
"
            ),
            "{}",
            table(&t).text
        );
    let plain = Table { change_tracking: Some(false), ..table_named("p") };
    assert!(
            table(&plain).text.ends_with(
                "GO\n\nIF EXISTS (SELECT 1 FROM sys.change_tracking_databases WHERE database_id = DB_ID())\n    ALTER TABLE [dbo].[p] ENABLE CHANGE_TRACKING;\nELSE\n    PRINT N'Change tracking on [dbo].[p] was not enabled, because the database has change tracking off.';\nGO\n"
            ),
            "{}",
            table(&plain).text
        );
}

#[test]
fn filegroups_and_partition_schemes_warn_for_the_heap_keys_indexes_and_large_values() {
    let on = |place: Place| Storage { place: Some(place), ..Storage::default() };
    let t = Table {
        keys: vec![Key {
            name: "PK_p".into(),
            primary: true,
            clustered: false,
            columns: vec![("id".into(), false)],
            storage: on(Place::Filegroup("FG keys".into())),
            computed: false,
        }],
        indexes: vec![Index { storage: on(Place::PartitionScheme("ps]x".into())), ..index_on("IX_p", 2, &["id"]) }],
        heap: Some(on(Place::PartitionScheme("ps".into()))),
        large_values: Some(Place::Filegroup("LOB".into())),
        ..table_named("p")
    };
    assert_eq!(
        table(&t).warnings,
        [
            "filegroup [LOB] for large values on [dbo].[p]",
            "filegroup [FG keys] for index [PK_p] on [dbo].[p]",
            "partition scheme [ps] on [dbo].[p]",
            "partition scheme [ps]]x] for index [IX_p] on [dbo].[p]"
        ]
    );
}

#[test]
fn sensitivity_classifications_replay_with_each_set_option() {
    let t = Table {
        classifications: vec![
            Classification {
                column: "id".into(),
                label: Some("Highly 'Confidential".into()),
                label_id: Some("b8b3c1b5-1d4c-4ab4-9c1c-0f4d6e2a3b11".into()),
                information_type: Some("Financial".into()),
                information_type_id: Some("c44193e1-0e58-4b2a-9001-f7d6e7bc1373".into()),
                rank: Some("HIGH".into()),
            },
            Classification { column: "b]x".into(), label: Some("Public".into()), ..Classification::default() },
        ],
        ..table_named("sc")
    };
    assert!(
            table(&t).text.ends_with(
                "GO

ADD SENSITIVITY CLASSIFICATION TO [dbo].[sc].[id] WITH (LABEL = N'Highly ''Confidential', LABEL_ID = N'b8b3c1b5-1d4c-4ab4-9c1c-0f4d6e2a3b11', INFORMATION_TYPE = N'Financial', INFORMATION_TYPE_ID = N'c44193e1-0e58-4b2a-9001-f7d6e7bc1373', RANK = HIGH);
ADD SENSITIVITY CLASSIFICATION TO [dbo].[sc].[b]]x] WITH (LABEL = N'Public');
GO
"
            ),
            "{}",
            table(&t).text
        );
}

#[test]
fn incremental_statistics_and_suppressed_duplicate_key_messages_warn() {
    let t = Table {
        keys: vec![Key {
            name: "PK_i".into(),
            primary: true,
            clustered: true,
            columns: vec![("id".into(), false)],
            storage: Storage {
                unscripted: Unscripted { incremental: true, ..Unscripted::default() },
                ..Storage::default()
            },
            computed: false,
        }],
        indexes: vec![Index {
            unique: true,
            storage: Storage {
                ignore_dup_key: true,
                unscripted: Unscripted { suppress_dup_key_messages: true, ..Unscripted::default() },
                ..Storage::default()
            },
            ..index_on("UX_i", 2, &["id"])
        }],
        ..table_named("i")
    };
    let ddl = table(&t);
    assert_eq!(
        ddl.warnings,
        [
            "STATISTICS_INCREMENTAL for index [PK_i] on [dbo].[i]",
            "SUPPRESS_DUP_KEY_MESSAGES for index [UX_i] on [dbo].[i]"
        ]
    );
    assert!(
        !ddl.text.contains("STATISTICS_INCREMENTAL") && !ddl.text.contains("SUPPRESS_DUP_KEY_MESSAGES"),
        "{}",
        ddl.text
    );
    assert!(
        ddl.text
            .contains("CREATE UNIQUE NONCLUSTERED INDEX [UX_i] ON [dbo].[i] ([id] ASC) WITH (IGNORE_DUP_KEY = ON);"),
        "{}",
        ddl.text
    );
}

#[test]
fn owners_cdc_full_text_hypothetical_indexes_numbered_procedures_signatures_and_mixed_compression_warn() {
    let t = Table {
        heap: Some(Storage {
            unscripted: Unscripted { mixed_compression: true, ..Unscripted::default() },
            ..Storage::default()
        }),
        omitted: vec![
            Omitted::Owner("app]r".into()),
            Omitted::ChangeDataCapture,
            Omitted::FullTextIndex,
            Omitted::HypotheticalIndex("hx".into()),
        ],
        ..table_named("t")
    };
    assert_eq!(
        table(&t).warnings,
        [
            "data compression that differs by partition on [dbo].[t]",
            "owner [app]]r] of [dbo].[t], set by ALTER AUTHORIZATION",
            "change data capture on [dbo].[t]",
            "full-text index on [dbo].[t]",
            "hypothetical index [hx] on [dbo].[t]",
        ]
    );
    let m = Module {
        omitted: vec![
            Omitted::RunsAsOwner("dbo".into()),
            Omitted::NumberedProcedure("2".into()),
            Omitted::Signature { kind: "counter signature by certificate".into(), by: "c".into() },
        ],
        ..procedure("CREATE PROCEDURE dbo.newname WITH EXECUTE AS OWNER AS SELECT 1")
    };
    assert_eq!(
        module(&m).warnings,
        [
            "the owner [dbo] that EXECUTE AS OWNER on [dbo].[newname] runs as",
            "numbered procedure [dbo].[newname];2",
            "counter signature by certificate [c] on [dbo].[newname]"
        ]
    );
}

#[test]
fn a_system_versioned_table_keeps_its_period_history_table_and_retention() {
    let t = Table {
        columns: vec![
            col("id", "int"),
            Column { generated: 1, ..col("vf", "datetime2(7)") },
            Column { generated: 2, hidden: true, ..col("vt", "datetime2(7)") },
        ],
        keys: vec![Key {
            name: "PK_t".into(),
            primary: true,
            clustered: true,
            columns: vec![("id".into(), false)],
            storage: Storage::default(),
            computed: false,
        }],
        period: Some(("vf".into(), "vt".into())),
        versioning: Some(Versioning {
            schema: "dbo".into(),
            name: "t_history".into(),
            retention: Some((6, "MONTH".into())),
        }),
        ..table_named("t")
    };
    assert_eq!(
        table(&t),
        Ddl::complete(format!(
            "{HEAD}CREATE TABLE [dbo].[t] (
    [id] int NOT NULL,
    [vf] datetime2(7) GENERATED ALWAYS AS ROW START NOT NULL,
    [vt] datetime2(7) GENERATED ALWAYS AS ROW END HIDDEN NOT NULL,
    CONSTRAINT [PK_t] PRIMARY KEY CLUSTERED ([id] ASC),
    PERIOD FOR SYSTEM_TIME ([vf], [vt])
) WITH (SYSTEM_VERSIONING = ON (HISTORY_TABLE = [dbo].[t_history], HISTORY_RETENTION_PERIOD = 6 MONTHS));
GO
"
        ))
    );
    let forever = Table { versioning: Some(Versioning { schema: "h".into(), name: "x".into(), retention: None }), ..t };
    assert!(table(&forever).text.contains(") WITH (SYSTEM_VERSIONING = ON (HISTORY_TABLE = [h].[x]));\n"));
    let history = Table { history_of: Some(("dbo".into(), "t".into())), ..table_named("t_history") };
    assert_eq!(table(&history).warnings, ["history table role for [dbo].[t] on [dbo].[t_history]"]);
}

#[test]
fn columnstore_indexes_keep_order_filter_and_options_under_the_index_set_options() {
    let cci = Index {
        order: vec!["id".into()],
        storage: Storage {
            compression: Some("COLUMNSTORE_ARCHIVE".into()),
            compression_delay: Some(10),
            ..Storage::default()
        },
        ..index_on("CCI", 5, &[])
    };
    assert_eq!(index(&cci, "[dbo].[c]", &[]), Some(Ddl::complete("CREATE CLUSTERED COLUMNSTORE INDEX [CCI] ON [dbo].[c] ORDER ([id]) WITH (DATA_COMPRESSION = COLUMNSTORE_ARCHIVE, COMPRESSION_DELAY = 10);\nGO\n".into())));
    let ncci = Index {
        include: vec!["id".into(), "a]b".into()],
        filter: Some("([id]>(0))".into()),
        storage: Storage {
            compression_delay: Some(0),
            deny_row_locks: true,
            deny_page_locks: true,
            ..Storage::default()
        },
        ..index_on("NCCI", 6, &[])
    };
    assert_eq!(
        index(&ncci, "[dbo].[c]", &[]),
        Some(Ddl::complete(format!(
            "{INDEX_OPTIONS}CREATE NONCLUSTERED COLUMNSTORE INDEX [NCCI] ON [dbo].[c] ([id], [a]]b]) WHERE ([id]>(0));\nGO\n"
        )))
    );
}

#[test]
fn rowstore_indexes_keep_their_options_and_a_disabled_index_replays_disabled() {
    let i = Index {
        unique: true,
        include: vec!["t".into()],
        storage: Storage {
            fill_factor: 70,
            pad_index: true,
            ignore_dup_key: true,
            deny_row_locks: true,
            deny_page_locks: true,
            compression: Some("ROW".into()),
            disabled: true,
            ..Storage::default()
        },
        ..index_on("IX opts", 2, &["g"])
    };
    assert_eq!(
            index(&i, "[dbo].[t]", &[]),
            Some(Ddl::complete(
                "CREATE UNIQUE NONCLUSTERED INDEX [IX opts] ON [dbo].[t] ([g] ASC) INCLUDE ([t]) WITH (PAD_INDEX = ON, IGNORE_DUP_KEY = ON, FILLFACTOR = 70, ALLOW_ROW_LOCKS = OFF, ALLOW_PAGE_LOCKS = OFF, DATA_COMPRESSION = ROW);\nGO\nALTER INDEX [IX opts] ON [dbo].[t] DISABLE;\nGO\n".into()
            ))
        );
}

#[test]
fn a_key_index_opens_as_its_constraint_with_its_options_properties_and_disabled_state() {
    let k = Key {
        name: "UQ_refd".into(),
        primary: false,
        clustered: false,
        columns: vec![("a".into(), false), ("b".into(), true)],
        storage: Storage { ignore_dup_key: true, deny_page_locks: true, disabled: true, ..Storage::default() },
        computed: false,
    };
    let props =
        [property("MS_Description", "the key", &[("SCHEMA", "dbo"), ("TABLE", "refd"), ("CONSTRAINT", "UQ_refd")])];
    assert_eq!(
            key_script(&k, "[dbo].[refd]", &props),
            Ddl::complete(
                "ALTER TABLE [dbo].[refd] ADD CONSTRAINT [UQ_refd] UNIQUE NONCLUSTERED ([a] ASC, [b] DESC) WITH (IGNORE_DUP_KEY = ON, ALLOW_PAGE_LOCKS = OFF);\nGO\n\nEXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'the key', @level0type = N'SCHEMA', @level0name = N'dbo', @level1type = N'TABLE', @level1name = N'refd', @level2type = N'CONSTRAINT', @level2name = N'UQ_refd';\nGO\nALTER INDEX [UQ_refd] ON [dbo].[refd] DISABLE;\nGO\n".into()
            )
        );
    let pk = Key {
        name: "PK_tickets".into(),
        primary: true,
        clustered: true,
        columns: vec![("id".into(), false)],
        storage: Storage::default(),
        computed: false,
    };
    assert_eq!(
        key_script(&pk, "[dbo].[tickets]", &[]).text,
        "ALTER TABLE [dbo].[tickets] ADD CONSTRAINT [PK_tickets] PRIMARY KEY CLUSTERED ([id] ASC);\nGO\n"
    );
}

#[test]
fn an_index_or_key_on_a_computed_column_gets_the_index_set_options() {
    let i = Index { computed: true, ..index_on("IX total", 2, &["total"]) };
    assert_eq!(
        index(&i, "[dbo].[t]", &[]).unwrap().text,
        format!("{INDEX_OPTIONS}CREATE NONCLUSTERED INDEX [IX total] ON [dbo].[t] ([total] ASC);\nGO\n")
    );
    let k = Key {
        name: "UQ_total".into(),
        primary: false,
        clustered: false,
        columns: vec![("total".into(), false)],
        storage: Storage::default(),
        computed: true,
    };
    assert!(
        key_script(&k, "[dbo].[t]", &[])
            .text
            .starts_with(&format!("{INDEX_OPTIONS}ALTER TABLE [dbo].[t] ADD CONSTRAINT [UQ_total]"))
    );
    let t = Table { keys: vec![k], ..table_named("t") };
    assert!(
        table(&t).text.starts_with(&format!("{HEAD}{INDEX_OPTIONS}CREATE TABLE [dbo].[t] (")),
        "{}",
        table(&t).text
    );
}

#[test]
fn xml_spatial_hash_and_unknown_indexes_warn_in_a_table_and_refuse_alone() {
    let t = Table {
        indexes: vec![
            index_on("IX x", 3, &["x"]),
            index_on("SIX", 4, &["g"]),
            index_on("H", 7, &["id"]),
            index_on("Q", 9, &["id"]),
            index_on("ok", 2, &["id"]),
        ],
        ..table_named("t")
    };
    let ddl = table(&t);
    assert_eq!(
        ddl.warnings,
        [
            "XML index [IX x] on [dbo].[t]",
            "spatial index [SIX] on [dbo].[t]",
            "hash index [H] on [dbo].[t]",
            "index of type 9 [Q] on [dbo].[t]"
        ]
    );
    assert!(ddl.text.ends_with("GO\n\nCREATE NONCLUSTERED INDEX [ok] ON [dbo].[t] ([id] ASC);\nGO\n"), "{}", ddl.text);
    assert_eq!(index(&index_on("IX x", 3, &["x"]), "[dbo].[t]", &[]), None);
}

#[test]
fn clr_and_encrypted_triggers_warn_and_take_their_properties_like_a_left_out_index() {
    let base = [("SCHEMA", "dbo"), ("TABLE", "t")];
    let t = Table {
        indexes: vec![index_on("IX x", 3, &["x"])],
        triggers: vec![
            Trigger::Clr { schema: "dbo".into(), name: "clr".into() },
            Trigger::Encrypted { schema: "dbo".into(), name: "enc]x".into() },
        ],
        properties: vec![
            property("MS_Description", "kept", &base),
            property("MS_Description", "xml", &[base[0], base[1], ("INDEX", "IX x")]),
            property("MS_Description", "clr", &[base[0], base[1], ("TRIGGER", "clr")]),
            property("MS_Description", "enc", &[base[0], base[1], ("TRIGGER", "enc]x")]),
            property("MS_Description", "column", &[base[0], base[1], ("COLUMN", "clr")]),
        ],
        ..table_named("t")
    };
    let ddl = table(&t);
    assert_eq!(
        ddl.warnings,
        [
            "XML index [IX x] on [dbo].[t]",
            "CLR trigger [dbo].[clr] on [dbo].[t]",
            "trigger [dbo].[enc]]x] on [dbo].[t], whose text is encrypted or hidden from this login"
        ]
    );
    assert!(ddl.text.contains("@value = N'kept'") && ddl.text.contains("@value = N'column'"), "{}", ddl.text);
    for gone in ["@value = N'xml'", "@value = N'clr'", "@value = N'enc'"] {
        assert!(!ddl.text.contains(gone), "{gone} in {}", ddl.text);
    }
}

#[test]
fn extended_properties_replay_for_the_table_its_parts_and_warn_for_other_types() {
    let base = [("SCHEMA", "we]ird s"), ("TABLE", "Par ent")];
    let t = Table {
        properties: vec![
            property("MS_Description", "table comment", &base),
            property("MS_Description", "it's masked", &[base[0], base[1], ("COLUMN", "masked")]),
            Property {
                base_type: Some("varchar".into()),
                ..property("note", "plain", &[base[0], base[1], ("INDEX", "UX ü")])
            },
            Property { value: None, base_type: None, ..property("empty", "", &[base[0], base[1], ("TRIGGER", "trg")]) },
            Property { base_type: Some("int".into()), ..property("Version", "3", &base) },
        ],
        ..Table { schema: "we]ird s".into(), ..table_named("Par ent") }
    };
    let ddl = table(&t);
    assert_eq!(ddl.warnings, ["extended property [Version] of type int on [we]]ird s].[Par ent]"]);
    assert!(
            ddl.text.ends_with(
                "GO

EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'table comment', @level0type = N'SCHEMA', @level0name = N'we]ird s', @level1type = N'TABLE', @level1name = N'Par ent';
EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'it''s masked', @level0type = N'SCHEMA', @level0name = N'we]ird s', @level1type = N'TABLE', @level1name = N'Par ent', @level2type = N'COLUMN', @level2name = N'masked';
EXEC sys.sp_addextendedproperty @name = N'note', @value = 'plain', @level0type = N'SCHEMA', @level0name = N'we]ird s', @level1type = N'TABLE', @level1name = N'Par ent', @level2type = N'INDEX', @level2name = N'UX ü';
EXEC sys.sp_addextendedproperty @name = N'empty', @value = NULL, @level0type = N'SCHEMA', @level0name = N'we]ird s', @level1type = N'TABLE', @level1name = N'Par ent', @level2type = N'TRIGGER', @level2name = N'trg';
GO
"
            ),
            "{}",
            ddl.text
        );
}

fn procedure(definition: &str) -> Module {
    Module {
        schema: "dbo".into(),
        name: "newname".into(),
        definition: definition.into(),
        ansi_nulls: true,
        quoted_identifier: true,
        ..Default::default()
    }
}

#[test]
fn a_module_keeps_its_text_under_its_set_options_and_its_properties() {
    let m = Module {
        ansi_nulls: false,
        properties: vec![property("MS_Description", "p", &[("SCHEMA", "dbo"), ("PROCEDURE", "newname")])],
        ..procedure("CREATE PROCEDURE dbo.newname AS SELECT 1;")
    };
    assert_eq!(
            module(&m),
            Ddl::complete(
                "SET ANSI_NULLS OFF\nGO\nSET QUOTED_IDENTIFIER ON\nGO\nCREATE PROCEDURE dbo.newname AS SELECT 1;\nGO\n\nEXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'p', @level0type = N'SCHEMA', @level0name = N'dbo', @level1type = N'PROCEDURE', @level1name = N'newname';\nGO\n".into()
            )
        );
}

#[test]
fn privileges_warn_for_tables_views_and_modules() {
    let grant = |privilege: &str, column: Option<&str>, change: Change| Privilege {
        name: privilege.into(),
        column: column.map(Into::into),
        grantee: "[app]".into(),
        change,
    };
    let t = Table {
        privileges: vec![grant("SELECT", None, Change::Granted), grant("UPDATE", Some("[qty]"), Change::Denied)],
        ..table_named("t")
    };
    assert_eq!(
        table(&t).warnings,
        ["privileges on [dbo].[t] (SELECT granted to [app], UPDATE ([qty]) denied to [app])"]
    );
    let v = View {
        module: procedure("CREATE VIEW dbo.newname AS SELECT 1"),
        privileges: vec![grant("SELECT", None, Change::Revoked)],
        ..View::default()
    };
    assert_eq!(view(&v).warnings, ["privileges on [dbo].[newname] (SELECT revoked from [app])"]);
    let m = Module {
        privileges: vec![grant("EXECUTE", None, Change::GrantedWithGrantOption)],
        ..procedure("CREATE PROCEDURE dbo.newname AS SELECT 1")
    };
    assert_eq!(module(&m).warnings, ["privileges on [dbo].[newname] (EXECUTE granted with grant option to [app])"]);
}

#[test]
fn a_renamed_or_moved_module_replays_under_its_current_name() {
    let text = |definition: &str, schema: &str| module(&Module { schema: schema.into(), ..procedure(definition) });
    assert_eq!(
        text("CREATE PROCEDURE oldname AS SELECT 1", "dbo"),
        Ddl::complete(format!("{HEAD}CREATE PROCEDURE [dbo].[newname] AS SELECT 1\nGO\n"))
    );
    assert_eq!(
        text("CREATE PROCEDURE [oldname] AS SELECT 1", "lab"),
        Ddl::complete(format!("{HEAD}CREATE PROCEDURE [lab].[newname] AS SELECT 1\nGO\n"))
    );
    assert_eq!(
        text("/* x */ CREATE   PROC dbo.oldname AS SELECT 'oldname'", "dbo"),
        Ddl::complete(format!("{HEAD}/* x */ CREATE   PROC [dbo].[newname] AS SELECT 'oldname'\nGO\n"))
    );
    assert_eq!(
        text("CREATE PROCEDURE dbo.newname AS SELECT 1", "we]ird s"),
        Ddl::complete(format!("{HEAD}CREATE PROCEDURE [we]]ird s].[newname] AS SELECT 1\nGO\n"))
    );
    assert_eq!(
        text("CREATE PROCEDURE newname AS SELECT 1", "lab"),
        Ddl::complete(format!("{HEAD}CREATE PROCEDURE [lab].[newname] AS SELECT 1\nGO\n"))
    );
    assert_eq!(
        text("create procedure [dbo].[newname] as select 1", "dbo"),
        Ddl::complete(format!("{HEAD}create procedure [dbo].[newname] as select 1\nGO\n"))
    );
    assert_eq!(
        text("CREATE PROCEDURE p AS SELECT 'unclosed", "dbo"),
        Ddl {
            text: format!("{HEAD}CREATE PROCEDURE p AS SELECT 'unclosed\nGO\n"),
            warnings: vec!["current name in the CREATE header on [dbo].[newname]".into()]
        }
    );
}

#[test]
fn a_trigger_on_a_renamed_or_moved_table_replays_on_its_current_table() {
    let trigger = |definition: &str| {
        module(&Module {
            schema: "dbo".into(),
            name: "trg".into(),
            definition: definition.into(),
            ansi_nulls: true,
            quoted_identifier: true,
            parent: Some(("dbo".into(), "new_t".into())),
            ..Default::default()
        })
    };
    assert_eq!(
        trigger("CREATE TRIGGER dbo.trg ON dbo.old_t AFTER INSERT AS SELECT 1").text,
        format!("{HEAD}CREATE TRIGGER dbo.trg ON [dbo].[new_t] AFTER INSERT AS SELECT 1\nGO\n")
    );
    assert_eq!(
        trigger("CREATE TRIGGER old_name ON old_t AFTER INSERT AS SELECT 1").text,
        format!("{HEAD}CREATE TRIGGER [dbo].[trg] ON [dbo].[new_t] AFTER INSERT AS SELECT 1\nGO\n")
    );
    assert_eq!(
        trigger("CREATE TRIGGER dbo.trg ON dbo.new_t AFTER INSERT AS SELECT 1").text,
        format!("{HEAD}CREATE TRIGGER dbo.trg ON dbo.new_t AFTER INSERT AS SELECT 1\nGO\n")
    );
}

#[test]
fn a_view_carries_its_indexes_under_the_index_set_options_its_triggers_and_properties() {
    let module = |name: &str, definition: &str| Module {
        schema: "dbo".into(),
        name: name.into(),
        definition: definition.into(),
        ansi_nulls: true,
        quoted_identifier: true,
        ..Default::default()
    };
    let v = View {
        module: module("v", "CREATE VIEW dbo.v WITH SCHEMABINDING AS SELECT id FROM dbo.t"),
        indexes: vec![Index {
            unique: true,
            on_view: true,
            storage: Storage { fill_factor: 90, ..Storage::default() },
            ..index_on("IX_v", 1, &["id"])
        }],
        triggers: vec![Trigger::Text(module(
            "v_ins",
            "CREATE TRIGGER dbo.v_ins ON dbo.v INSTEAD OF INSERT AS SELECT 1",
        ))],
        properties: vec![property("MS_Description", "bound", &[("SCHEMA", "dbo"), ("VIEW", "v")])],
        ..View::default()
    };
    assert_eq!(
            view(&v),
            Ddl::complete(format!(
                "{HEAD}CREATE VIEW dbo.v WITH SCHEMABINDING AS SELECT id FROM dbo.t
GO

{INDEX_OPTIONS}CREATE UNIQUE CLUSTERED INDEX [IX_v] ON [dbo].[v] ([id] ASC) WITH (FILLFACTOR = 90);
GO

{HEAD}CREATE TRIGGER dbo.v_ins ON dbo.v INSTEAD OF INSERT AS SELECT 1
GO

EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'bound', @level0type = N'SCHEMA', @level0name = N'dbo', @level1type = N'VIEW', @level1name = N'v';
GO
"
            ))
        );
}

#[test]
fn sequences_types_and_synonyms_script_as_create() {
    let sequence = SequenceScript {
        schema: "dbo".into(),
        name: "order_number".into(),
        type_name: "bigint".into(),
        start: "1000".into(),
        increment: "10".into(),
        min: "-9223372036854775808".into(),
        max: "9223372036854775807".into(),
        cache: SequenceCache::Size("50".into()),
        cycle: false,
        privileges: vec![Privilege {
            name: "UPDATE".into(),
            column: None,
            grantee: "[app]".into(),
            change: Change::Granted,
        }],
        omitted: vec![Omitted::Owner("bob".into())],
    };
    let ddl = sequence_script(&sequence);
    assert_eq!(
        ddl.text,
        "CREATE SEQUENCE [dbo].[order_number] AS bigint START WITH 1000 INCREMENT BY 10 MINVALUE -9223372036854775808 MAXVALUE 9223372036854775807 CACHE 50 NO CYCLE;\n"
    );
    assert_eq!(
        ddl.warnings,
        [
            "privileges on [dbo].[order_number] (UPDATE granted to [app])",
            "owner [bob] of [dbo].[order_number], set by ALTER AUTHORIZATION"
        ]
    );
    assert_eq!(
        alias_type("dbo", "phone", "nvarchar(20)", true, &[], &[]).text,
        "CREATE TYPE [dbo].[phone] FROM nvarchar(20) NULL;\n"
    );
    let column = TableTypeColumn {
        name: "value".into(),
        type_name: "int".into(),
        nullable: true,
        identity: false,
        computed: false,
        defaulted: true,
    };
    let table = table_type("dbo", "items", &[column], &["primary key [PK_items] on [dbo].[items]".into()], &[], &[]);
    assert_eq!(table.text, "CREATE TYPE [dbo].[items] AS TABLE (\n    [value] int NULL\n);\n");
    assert_eq!(table.warnings, ["column default on [dbo].[items].[value]", "primary key [PK_items] on [dbo].[items]"]);
    assert_eq!(
        synonym_script("dbo", "customers_all", "[dbo].[customers]", &[], &[]).text,
        "CREATE SYNONYM [dbo].[customers_all] FOR [dbo].[customers];\n"
    );
}
