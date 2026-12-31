//! What changed in each version, in place of the About tab until Back is pressed.
use asprena_core::config::Language;
use asprena_core::theme::Theme;
use asprena_gui::{button, label, Part, Style};

use crate::state::AppState;
use crate::ui::parts::{self, section};

struct Version {
    name: &'static str,
    date: &'static str,
    /// English, Japanese.
    changes: &'static [(&'static str, &'static str)],
}

/// The newest first. Only versions that were made public, and only what a user notices.
const VERSIONS: &[Version] = &[
    Version {
        name: "0.1.0",
        date: "2027-01-01",
        changes: &[
            ("The first stable version.", "最初の安定版です。"),
            ("When a new version is out, the top of the settings says so.", "新しい版が出ると、設定の一番上に出ます。"),
            ("A new version found in VR is downloaded after SteamVR closes.", "VR の中で見つけた新しい版は、SteamVR を閉じた後にダウンロードします。"),
        ],
    },
    Version {
        name: "0.1.0-beta.2",
        date: "2026-12-31",
        changes: &[
            ("The tutorial is new: it goes on when you have done what it asks for.", "チュートリアルを作り直しました。実際に操作すると、次へ進みます。"),
            ("Asprena uses less CPU and GPU while panels are shown.", "パネルを出している間の、CPU と GPU の負荷を減らしました。"),
        ],
    },
    Version { name: "0.1.0-beta.1", date: "2026-12-31", changes: &[("The first public beta.", "最初のベータ版です。")] },
];

pub fn changelog(p: &mut Part, state: &mut AppState, theme: &Theme) {
    p.row(|p| {
        if button(p, state.t("tutorial.back")).clicked {
            state.changelog_open = false;
        }
        p.space(6.0);
        label(p, Style::size(18.0).color(parts::text(theme, 1.0)).of(state.t("update.history")));
    });
    p.space(4.0);
    for version in VERSIONS {
        section(p, theme, version.name, |p| {
            label(p, Style::size(12.0).color(parts::dim(theme, 0.9)).of(version.date));
            for (en, ja) in version.changes {
                let words = if state.language == Language::Ja { ja } else { en };
                label(p, Style::size(13.0).color(parts::text(theme, 0.95)).of(&format!("・{words}")));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    /// A new version needs its entry.
    #[test]
    fn this_version_is_the_first() {
        assert_eq!(super::VERSIONS[0].name, env!("CARGO_PKG_VERSION"));
    }
}
