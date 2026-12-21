//! The brain worker: owns `BrainHost` on a thread of its own, because
//! starting a brain blocks up to 60 s. Also resolves the Private-mode app
//! there (window enumeration, a capture device to list monitors).

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use heffy_client_core::driver::OwnerSource;
use heffy_client_core::privacy::{TargetBinding, WindowInfo};
use heffy_client_core::protocol::DisplayInfo;
use heffy_client_core::session::OwnerAuth;

use super::applog::log;
use super::ports::*;
use crate::brainhost::BrainHost;

/// Why a connection got no owner proof (S5): the driver says it and retries.
const OWNER_REFUSED: &str =
    "the brain's port is held by another program or the brain is not running; nothing was sent to it";

pub struct BrainWorker {
    tx: Sender<BrainReq>,
    host: Arc<Mutex<BrainHost>>,
}

impl BrainWorker {
    pub fn spawn(host: BrainHost, out: Sender<Internal>, wake: Wake) -> Result<BrainWorker, String> {
        let host = Arc::new(Mutex::new(host));
        let (tx, rx) = channel::<BrainReq>();
        let h = host.clone();
        std::thread::Builder::new()
            .name("heffy-brain-host".into())
            .spawn(move || {
                #[cfg(windows)]
                let _ = heffy_windows::win::init();
                let send = |m: Internal| {
                    if out.send(m).is_ok() {
                        wake();
                    }
                };
                while let Ok(first) = rx.recv() {
                    // Only the newest Ensure matters; Check and Stop all run.
                    let mut reqs = vec![first];
                    reqs.extend(rx.try_iter());
                    let last_ensure = reqs.iter().rposition(|r| matches!(r, BrainReq::Ensure { .. }));
                    for (i, req) in reqs.into_iter().enumerate() {
                        match req {
                            BrainReq::Ensure {
                                generation,
                                settings,
                                keys,
                                private,
                            } => {
                                if Some(i) != last_ensure {
                                    continue;
                                }
                                let mut host = lock(&h);
                                let view = host.ensure_with_progress(&settings, &keys, &mut |v| {
                                    send(Internal::Brain {
                                        generation,
                                        view: v.clone(),
                                        done: None,
                                    })
                                });
                                let owned = host.is_ours() && settings.auto_start_brain;
                                let (url, moved) = if owned {
                                    (host.url(), host.moved())
                                } else {
                                    (None, None)
                                };
                                let held_by = host.held_by();
                                for note in host.notes() {
                                    log(&format!("brain {note}"));
                                }
                                drop(host);
                                let target = match private {
                                    Some(name) if view.state == crate::contracts::BrainState::Ready => {
                                        resolve_target(&name).map(Some)
                                    }
                                    _ => Ok(None),
                                };
                                send(Internal::Brain {
                                    generation,
                                    view,
                                    done: Some(BrainDone {
                                        owned,
                                        target,
                                        url,
                                        moved,
                                        held_by,
                                    }),
                                });
                            }
                            BrainReq::Check => {
                                if let Some(why) = lock(&h).exited() {
                                    send(Internal::BrainExited(why));
                                }
                            }
                            BrainReq::RepairHomeAccess { generation } => {
                                let result = crate::home_acl::request_repair();
                                send(Internal::HomeAccessRepaired { generation, result });
                            }
                            BrainReq::Stop => {
                                lock(&h).stop();
                                send(Internal::BrainStopped);
                            }
                        }
                    }
                }
                lock(&h).stop();
            })
            .map_err(|e| format!("cannot start the brain thread: {e}"))?;
        Ok(BrainWorker { tx, host })
    }
}

impl BrainPort for BrainWorker {
    fn send(&mut self, req: BrainReq) {
        let _ = self.tx.send(req);
    }

    fn owner(&self) -> Option<OwnerSource> {
        let host = self.host.clone();
        Some(Box::new(move |endpoints| {
            // A start or restart holds this lock. Retry on a new socket
            // instead of keeping the current one waiting for up to 60 s.
            let host = host
                .try_lock()
                .map_err(|_| "The brain is busy. Retrying.".to_string())?;
            let o = host.owner_for(endpoints).ok_or_else(|| OWNER_REFUSED.to_string())?;
            Ok(OwnerAuth {
                nonce: o.nonce,
                app_proof: o.app_proof,
                expected_brain_proof: o.expected_brain_proof,
            })
        }))
    }
}

/// The running instance of `name` and the display that shows most of its
/// top window (the CLI's choice, `runner::run_with_output`).
#[cfg(windows)]
fn resolve_target(name: &str) -> Result<Target, String> {
    use heffy_client_core::backend::Capture;
    let binding = heffy_windows::win::find_target(name)?;
    let cap = heffy_windows::win::capture::WinCapture::new(Some(binding))?;
    let displays = cap.displays();
    let display = match displays.as_slice() {
        [] => return Err("No display found.".into()),
        [only] => only.id,
        _ => private_display(binding, &displays, &cap.windows())
            .ok_or_else(|| format!("No window of {name} is visible on any display. Bring it to the front."))?,
    };
    Ok(Target {
        binding,
        display,
        name: name.to_string(),
    })
}

#[cfg(not(windows))]
fn resolve_target(_name: &str) -> Result<Target, String> {
    Err("Private mode needs Windows".into())
}

/// Same rule as core's `privacy::private_display` (crate-private there):
/// the first visible window of the instance, the display with the largest
/// part of it, the earlier display on a tie.
pub fn private_display(binding: TargetBinding, displays: &[DisplayInfo], windows: &[WindowInfo]) -> Option<u32> {
    for w in windows.iter().filter(|w| w.owner == binding && w.on_screen) {
        let mut best = None;
        let mut area = 0.0;
        for d in displays {
            let [x, y] = d.origin;
            let x1 = w.rect[0].max(x);
            let y1 = w.rect[1].max(y);
            let x2 = (w.rect[0] + w.rect[2]).min(x + d.width_pt);
            let y2 = (w.rect[1] + w.rect[3]).min(y + d.height_pt);
            if x2 > x1 && y2 > y1 && (x2 - x1) * (y2 - y1) > area {
                area = (x2 - x1) * (y2 - y1);
                best = Some(d.id);
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}
