//! `--headless`: load one page, save what was asked for, and exit.

use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustrome_core::settings::Settings;
use servo::{
    EventLoopWaker, JSValue, LoadStatus, RenderingContext, RgbaImage, SoftwareRenderingContext,
    WebView, WebViewBuilder,
};
use url::Url;
use winit::dpi::PhysicalSize;

use crate::cli::Arguments;
use crate::engine::{Delegate, Engine, EngineConfig, EngineEvent};

#[derive(Clone, Default)]
struct Waker(Arc<(Mutex<bool>, Condvar)>);

impl Waker {
    fn wait(&self, limit: Duration) {
        let (flag, condition) = &*self.0;
        let guard = flag.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut guard, _) = condition
            .wait_timeout_while(guard, limit, |woken| !*woken)
            .unwrap_or_else(PoisonError::into_inner);
        *guard = false;
    }
}

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        let (flag, condition) = &*self.0;
        *flag.lock().unwrap_or_else(PoisonError::into_inner) = true;
        condition.notify_one();
    }
}

struct Runner {
    engine: Engine,
    webview: WebView,
    context: Rc<SoftwareRenderingContext>,
    waker: Waker,
    deadline: Instant,
}

pub fn run(arguments: &Arguments, url: Url) -> Result<(), String> {
    let waker = Waker::default();
    let engine = Engine::start(
        EngineConfig {
            storage: None,
            certificate_file: arguments.certificate_file.as_deref(),
            settings: &Settings::default(),
            headless: true,
        },
        waker.clone_box(),
    );
    let (width, height) = arguments.window_size;
    let context = SoftwareRenderingContext::new(PhysicalSize::new(width, height))
        .map(Rc::new)
        .map_err(|error| format!("could not start software rendering: {error:?}"))?;
    let webview = WebViewBuilder::new(&engine.servo, context.clone())
        .delegate(Delegate::new(engine.queue.clone()))
        .url(url)
        .build();
    webview.set_focused(true);
    webview.show();

    let runner = Runner {
        engine,
        webview,
        context,
        waker,
        deadline: Instant::now() + Duration::from_secs(arguments.timeout),
    };
    runner.wait_for_load()?;
    if arguments.dump_dom {
        println!("{}", runner.dump_dom()?);
    }
    if let Some(path) = &arguments.screenshot {
        save_png(&runner.screenshot()?, path)?;
    }
    Ok(())
}

impl Runner {
    fn spin(&self, mut handle: impl FnMut(EngineEvent)) -> Result<(), String> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("the page took too long; allow more time with --timeout".into());
        }
        self.waker.wait(remaining.min(Duration::from_millis(16)));
        self.engine.spin();
        while let Some((_, event)) = self.engine.queue.pop() {
            match event {
                EngineEvent::FrameReady => {
                    self.webview.paint();
                    self.context.present();
                }
                EngineEvent::Crashed(reason) => return Err(format!("the page crashed: {reason}")),
                // Requests that are dropped get their default answer.
                event => handle(event),
            }
        }
        if self.engine.queue.has_failed() {
            return Err("the engine stopped unexpectedly".into());
        }
        Ok(())
    }

    fn wait_for_load(&self) -> Result<(), String> {
        let mut complete = false;
        while !complete {
            self.spin(|event| {
                if let EngineEvent::LoadStatusChanged(LoadStatus::Complete) = event {
                    complete = true;
                }
            })?;
        }
        Ok(())
    }

    fn wait_for<T>(&self, slot: &Rc<std::cell::RefCell<Option<T>>>) -> Result<T, String> {
        loop {
            if let Some(value) = slot.borrow_mut().take() {
                return Ok(value);
            }
            self.spin(drop)?;
        }
    }

    fn dump_dom(&self) -> Result<String, String> {
        let slot = Rc::new(std::cell::RefCell::new(None));
        let output = slot.clone();
        self.webview
            .evaluate_javascript("document.documentElement.outerHTML", move |result| {
                *output.borrow_mut() = Some(result)
            });
        match self.wait_for(&slot)? {
            Ok(JSValue::String(html)) => Ok(html),
            Ok(_) => Err("the page has no document".into()),
            Err(error) => Err(format!("could not read the page: {error:?}")),
        }
    }

    fn screenshot(&self) -> Result<RgbaImage, String> {
        let slot = Rc::new(std::cell::RefCell::new(None));
        let output = slot.clone();
        self.webview
            .take_screenshot(None, move |result| *output.borrow_mut() = Some(result));
        self.wait_for(&slot)?
            .map_err(|error| format!("could not take a screenshot: {error:?}"))
    }
}

pub fn save_png(image: &RgbaImage, path: &Path) -> Result<(), String> {
    image
        .save_with_format(path, image::ImageFormat::Png)
        .map_err(|error| format!("could not write {}: {error}", path.display()))
}
