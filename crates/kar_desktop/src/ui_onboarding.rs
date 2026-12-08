//! The first-run route belongs to the primary window. An interlude replay never changes the chat.
use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};
use kui::{
    components::ai_mascot::{AiMascot, MascotTone},
    primitives::pro_icons::{ProIcon, pro_icon},
};

use crate::{
    client_store::{desktop_preference, write_desktop_preference},
    github_auth::GitHubAuthStatus,
    kar_bridge::{GitHubAccountAction, KarCommand},
    onboarding_audio::{IntroAudio, UiSfx},
    ui_motion::{Tactile, isolated_spinner, text_button_sm},
    ui_onboarding_film::{FILM_DURATION, film},
    ui_primitives::{HEADER_H, StudioPalette, mono_font, titlebar_row, ui_font},
    workbench::{KarWorkbench, WorkbenchConfig},
};

const CHECKPOINT: &str = "onboarding-v1";
const REDUCED_DURATION: Duration = Duration::from_millis(1200);

#[derive(Default)]
pub(crate) enum Onboarding {
    #[default]
    Hidden,
    Welcome,
    Film {
        start: Instant,
        reduced: bool,
        audio: Option<IntroAudio>,
    },
}

impl Onboarding {
    pub(crate) fn requires_github(&self) -> bool {
        matches!(self, Self::Welcome)
    }
}

fn checkpoint(dir: &Path, value: &str) {
    if let Err(err) = write_desktop_preference(dir, CHECKPOINT, value) {
        log::warn!("Could not save first-run progress: {err}");
    }
}

fn first_screen(dir: &Path) -> Onboarding {
    match desktop_preference(dir, CHECKPOINT).as_deref() {
        Some("welcome" | "connect") => return Onboarding::Welcome,
        Some(_) => return Onboarding::Hidden,
        None => {}
    }

    // Check before the store or project registry is seeded by the workbench.
    let fresh = match std::fs::read_dir(dir) {
        Err(err) => err.kind() == io::ErrorKind::NotFound,
        Ok(mut entries) => !entries.any(|entry| {
            entry.map_or(true, |entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.ends_with(".karchat")
                    || matches!(
                        name.as_ref(),
                        "last-chat"
                            | "agent-choice"
                            | "appearance"
                            | "language"
                            | "desktop_preferences.json"
                            | "kar_desktop_projects.json"
                            | "keybindings.json"
                            | "sidebar-width"
                            | "split-ratio"
                    )
            })
        }),
    };
    if fresh {
        checkpoint(dir, "welcome");
        Onboarding::Welcome
    } else {
        Onboarding::Hidden
    }
}

impl KarWorkbench {
    /// Used for an ordinary desktop launch, as opposed to an explicit document or workbench route.
    pub fn new_primary(
        config: WorkbenchConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let screen = first_screen(&config.chat_dir);
        let wb = Self::new_with_onboarding(config, screen, window, cx);
        if wb.onboarding.requires_github() {
            wb.focus_handle.focus(window, cx);
        }
        wb
    }

    pub(crate) fn start_github_sign_in(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.github_auth_status,
            GitHubAuthStatus::Authenticating | GitHubAuthStatus::DeviceCodeReady(_)
        ) {
            return;
        }
        self.github_auth_status = GitHubAuthStatus::Authenticating;
        self.bridge.send(KarCommand::GitHubAccount(GitHubAccountAction::SignInWithGhCli));
        cx.notify();
    }

    pub(crate) fn cancel_github_sign_in(&mut self, cx: &mut Context<Self>) {
        self.bridge.send(KarCommand::GitHubAccount(GitHubAccountAction::CancelSignIn));
        self.github_auth_status = GitHubAuthStatus::SignedOut;
        cx.notify();
    }

    pub(crate) fn replay_intro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_open || !matches!(self.onboarding, Onboarding::Hidden) {
            return;
        }
        let reduced = kui::primitives::family::disabled_motion(cx);
        let start = Instant::now();
        self.onboarding = Onboarding::Film {
            start,
            reduced,
            audio: (!reduced).then(IntroAudio::start_film),
        };
        let duration = if reduced {
            REDUCED_DURATION
        } else {
            FILM_DURATION
        };
        // macOS may suspend frame callbacks for a covered or minimized window.
        cx.spawn_in(window, async move |weak, cx| {
            cx.background_executor().timer(duration).await;
            let _ = weak.update_in(cx, |wb, window, cx| {
                if matches!(wb.onboarding, Onboarding::Film { start: current, .. } if current == start) {
                    wb.end_intro(window, cx);
                }
            });
        })
        .detach();
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn end_intro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Onboarding::Film { start, reduced, audio } = &self.onboarding else {
            return;
        };
        if !*reduced
            && start.elapsed() + Duration::from_millis(80) < FILM_DURATION
            && let Some(stream) = audio
        {
            stream.play_sfx(UiSfx::Dismiss);
        }
        self.onboarding = Onboarding::Hidden;
        crate::ui_onboarding_film::evict_flight_artwork(window, cx);
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn finish_github_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.onboarding.requires_github()
            || !matches!(self.github_auth_status, GitHubAuthStatus::SignedIn(_))
        {
            return;
        }
        checkpoint(&self.config.chat_dir, "done");
        self.onboarding = Onboarding::Hidden;
        self.focus_handle.focus(window, cx);
        cx.on_next_frame(window, |wb, window, cx| {
            if !wb.ide_active() {
                wb.composer_editor.update(cx, |editor, cx| editor.focus(window, cx));
            }
        });
        cx.notify();
    }

    fn render_github_welcome(
        &self,
        s: &StudioPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let loc = self.ui_locale;
        let compact = window.viewport_size().height < px(500.);
        let mark_side = if compact { 58. } else { 76. };
        let title_size = if compact { 38. } else { 52. };
        let mascot = window
            .use_keyed_state(("kwork-welcome-bot", usize::from(compact)), cx, |_, cx| {
                cx.new(|_| AiMascot::new("Kwork Bot")
                    .with_size(mark_side)
                    .with_tone(MascotTone::Accent)
                    .follow_pointer(false))
            })
            .read(cx)
            .clone();

        let actions = match &self.github_auth_status {
            GitHubAuthStatus::Authenticating => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .id("welcome-github-connecting")
                .role(Role::Status)
                .text_color(s.muted)
                .child(isolated_spinner("welcome-gh-spin", 14., s.muted, window, cx))
                .child(loc.pick("正在连接 GitHub…", "Connecting to GitHub…"))
                .into_any_element(),
            GitHubAuthStatus::DeviceCodeReady(prompt) => {
                let code = prompt.user_code.clone();
                let target = prompt.verification_uri.clone();
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("welcome-github-waiting")
                            .role(Role::Status)
                            .text_color(s.muted)
                            .child(loc.pick("在浏览器中完成 GitHub 授权", "Approve the sign-in on GitHub")),
                    )
                    .child(
                        div()
                            .font_family(mono_font(cx))
                            .text_size(s.font_size(20.))
                            .child(code.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                text_button_sm(
                                    "welcome-github-device",
                                    loc.pick("复制验证码并打开 GitHub", "Copy code and open GitHub"),
                                    s,
                                )
                                .on_press(cx, move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                                    cx.open_url(&target);
                                }),
                            )
                            .child(
                                text_button_sm("welcome-github-cancel", loc.pick("取消", "Cancel"), s)
                                    .on_press(cx, |wb, _, cx| wb.cancel_github_sign_in(cx)),
                            ),
                    )
                    .into_any_element()
            }
            status => {
                let sign_in = loc.pick("使用 GitHub 登录", "Sign in with GitHub");
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .when(matches!(status, GitHubAuthStatus::Error(_)), |col| {
                        col.child(
                            div()
                                .id("welcome-github-error")
                                .role(Role::Status)
                                .text_color(s.muted)
                                .child(loc.pick("GitHub 登录未完成，请重试。", "GitHub sign-in didn’t finish. Try again.")),
                        )
                    })
                    .child(
                        div()
                            .debug_selector(|| "onboarding-sign-in".into())
                            .child(
                                Tactile::ghost("onboarding-login", s)
                                    .h(px(42.))
                                    .px(px(14.))
                                    .gap(px(10.))
                                    .text_color(s.ink)
                                    .text_size(s.font_size(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .aria(sign_in)
                                    .child(sign_in)
                                    .child(pro_icon(ProIcon::ArrowRight, 15., s.ink))
                                    .on_press(cx, |wb, _, cx| wb.start_github_sign_in(cx)),
                            ),
                    )
                    .into_any_element()
            }
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(20.))
            .pt(px(HEADER_H))
            .pb(px(if compact { 36. } else { 132. }))
            .child(mascot)
            .child(
                div()
                    .text_size(s.font_size(title_size))
                    .line_height(s.line_height(title_size + 8.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::APP_NAME),
            )
            .child(
                div()
                    .mt(px(if compact { 12. } else { 23. }))
                    .text_size(s.font_size(17.))
                    .line_height(s.line_height(24.))
                    .text_color(s.muted)
                    .text_center()
                    .child(loc.pick("在本机与智能体协作。", "Work with agents on your machine.")),
            )
            .child(div().mt(px(if compact { 16. } else { 32. })).child(actions))
    }

    pub(crate) fn onboarding_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = StudioPalette::get(cx);
        let loc = self.ui_locale;
        let view = match &self.onboarding {
            Onboarding::Hidden => return None,
            Onboarding::Welcome => self.render_github_welcome(&s, window, cx).into_any_element(),
            Onboarding::Film { start, reduced, .. } => {
                let elapsed = start.elapsed();
                if !reduced && window.is_visible() {
                    window.request_animation_frame();
                }
                let skip = loc.pick("跳过", "Skip");
                let dark_stage = !*reduced && elapsed.as_secs_f32() < 3.55;
                let (pill_rest, pill_hover, pill_ink) = if dark_stage {
                    (
                        rgba(0x0f172ab8).into(),
                        rgba(0x1e293bd8).into(),
                        rgb(0xe2e8f0).into(),
                    )
                } else {
                    (rgba(0xffffffdc).into(), white(), rgb(0x334155).into())
                };
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .child(film(elapsed, *reduced, window, cx))
                    .child(
                        div().absolute().top(px(14.)).right(px(18.)).child(
                            Tactile::ghost("onboarding-skip-film", &s)
                                .h(px(30.))
                                .px(px(12.))
                                .radius(15.)
                                .gap(px(5.))
                                .fills(pill_rest, pill_hover)
                                .text_color(pill_ink)
                                .text_size(px(12.5))
                                .aria(skip)
                                .child(skip)
                                .child(pro_icon(ProIcon::ChevronRight, 13., pill_ink))
                                .on_press(cx, |wb, window, cx| wb.end_intro(window, cx)),
                        ),
                    )
                    .into_any_element()
            }
        };
        Some(
            div()
                .id("onboarding")
                .size_full()
                .relative()
                .bg(s.stage)
                .font_family(ui_font(cx))
                .text_color(s.ink)
                .track_focus(&self.focus_handle)
                .capture_key_down(cx.listener(|wb, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.modifiers.modified() {
                        return;
                    }
                    match ev.keystroke.key.as_str() {
                        "enter" if wb.onboarding.requires_github() && wb.focus_handle.is_focused(window) => {
                            wb.start_github_sign_in(cx);
                        }
                        "escape" if matches!(wb.onboarding, Onboarding::Film { .. }) => {
                            wb.end_intro(window, cx);
                        }
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
                .child(view)
                .child(
                    // Keep the top frameless window strip draggable without blocking the top-right Skip button.
                    titlebar_row(window)
                        .absolute()
                        .top_0()
                        .left_0()
                        .right(px(110.))
                        .h(px(HEADER_H.min(44.))),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{CHECKPOINT, Onboarding, checkpoint, first_screen};

    #[cfg(debug_assertions)]
    #[test]
    fn first_run_stays_on_welcome_until_github_sign_in_succeeds() {
        use gpui::{Modifiers, TestAppContext};

        use crate::{
            github_auth::{GitHubAccountProfile, GitHubAuthStatus},
            kar_bridge::{GitHubAccountAction, KarCommand},
            workbench::{KarWorkbench, WorkbenchConfig},
        };

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let chat_dir = root.join("chats");
        let config = WorkbenchConfig {
            workspace_dir: root.clone(),
            chat_dir: chat_dir.clone(),
            docs_dir: root.join("docs"),
            resume_last_chat: false,
            ..WorkbenchConfig::default()
        };
        let mut app = TestAppContext::single();
        app.update(crate::init_runtime_ui);
        let (commands, recorded) = async_channel::unbounded();
        let (view, window) = app.add_window_view(|window, cx| {
            let mut wb = KarWorkbench::new_primary(config, window, cx);
            wb.bridge.tx = commands;
            wb
        });
        window.run_until_parked();
        window.simulate_keystrokes("escape");
        window.update(|_, cx| assert!(view.read(cx).onboarding.requires_github()));

        let sign_in = window.debug_bounds("onboarding-sign-in").unwrap();
        window.simulate_click(sign_in.center(), Modifiers::default());
        assert!(std::iter::from_fn(|| recorded.try_recv().ok()).any(|command| matches!(
            command,
            KarCommand::GitHubAccount(GitHubAccountAction::SignInWithGhCli)
        )));
        window.update(|window, cx| {
            view.update(cx, |wb, cx| {
                assert!(matches!(wb.github_auth_status, GitHubAuthStatus::Authenticating));
                wb.finish_github_onboarding(window, cx);
                assert!(wb.onboarding.requires_github());

                let profile: GitHubAccountProfile = serde_json::from_value(serde_json::json!({
                    "login": "local-fixture",
                    "html_url": "https://github.com/local-fixture",
                }))
                .unwrap();
                wb.github_auth_status = GitHubAuthStatus::SignedIn(profile);
                wb.finish_github_onboarding(window, cx);
                assert!(matches!(wb.onboarding, Onboarding::Hidden));
            });
        });
        assert!(matches!(first_screen(&chat_dir), Onboarding::Hidden));
    }

    #[test]
    fn fresh_profile_resumes_its_checkpoint_and_existing_chats_bypass_welcome() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("chats");
        assert!(matches!(first_screen(&dir), Onboarding::Welcome));
        assert!(matches!(first_screen(&dir), Onboarding::Welcome));
        checkpoint(&dir, "connect");
        assert!(matches!(first_screen(&dir), Onboarding::Welcome));
        checkpoint(&dir, "done");
        assert!(matches!(first_screen(&dir), Onboarding::Hidden));

        for name in [
            "old.karchat",
            "desktop_preferences.json",
            "agent-choice",
            "kar_desktop_projects.json",
        ] {
            let dir = temp.path().join(name.replace('.', "_"));
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join(name), "").unwrap();
            assert!(matches!(first_screen(&dir), Onboarding::Hidden));
            assert!(!dir.join(CHECKPOINT).exists());
        }
    }
}
