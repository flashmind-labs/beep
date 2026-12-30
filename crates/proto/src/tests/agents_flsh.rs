use super::*;

fn model(name: &str) -> FlshModel {
    name.parse().expect("a valid model")
}

fn rule(name: &str, tokens: Option<u32>) -> FlshModelRule {
    FlshModelRule {
        model: model(name),
        autocompact: FlshAutoCompact {
            enabled: true,
            tokens,
        },
        inherits_compaction: false,
        quantizations: None,
        only: None,
    }
}

/// A rule a released desktop wrote, with only a model and its compaction,
/// reads as its own compaction and the quantizations for all models.
#[test]
fn an_older_rule_reads_with_its_own_compaction() {
    #[derive(serde::Serialize)]
    struct Older {
        model: FlshModel,
        autocompact: FlshAutoCompact,
    }
    let older = Older {
        model: model("openrouter:vendor/model"),
        autocompact: FlshAutoCompact {
            enabled: false,
            tokens: None,
        },
    };
    let bytes = rmp_serde::to_vec(&older).expect("encodes");
    let read: FlshModelRule = crate::lenient::from_slice(&bytes).expect("reads");
    assert_eq!(
        read,
        FlshModelRule {
            autocompact: older.autocompact,
            ..rule("openrouter:vendor/model", None)
        }
    );
}
