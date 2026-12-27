//! HTTP/1.1 idle connection reuse within a single browser window. Connections
//! are never shared between origins, windows, CLI fetches or trust stores.
use super::*;

const IDLE_FOR: Duration = Duration::from_secs(8);
const MAX_IDLE: usize = 3;

enum Stream {
    Plain(Timed),
    Tls(Box<StreamOwned<ClientConnection, Timed>>),
}

impl Stream {
    fn open(
        url: &Url,
        start: Instant,
        config: Option<Arc<ClientConfig>>,
        public: bool,
        retry: bool,
    ) -> io::Result<Self> {
        let host = url
            .host_str()
            .ok_or_else(|| invalid("Missing host"))?
            .trim_matches(['[', ']']);
        let port = url
            .port_or_known_default()
            .ok_or_else(|| invalid("Invalid port"))?;
        if url.scheme() == "https" {
            let name = ServerName::try_from(host.to_owned())
                .map_err(|_| invalid("TLS: invalid server name"))?;
            let config = config.ok_or_else(|| invalid("Missing TLS configuration"))?;
            let connection = ClientConnection::new(config, name).map_err(io::Error::other)?;
            Ok(Self::Tls(Box::new(StreamOwned::new(
                connection,
                connect(host, port, start, public, retry)?,
            ))))
        } else {
            Ok(Self::Plain(connect(host, port, start, public, retry)?))
        }
    }
    fn exchange(
        &mut self,
        url: Url,
        start: Instant,
        started: &mut bool,
        initiator: Option<&str>,
        limit: Option<usize>,
        languages: [&'static str; 2],
    ) -> io::Result<(Reply, bool)> {
        match self {
            Self::Plain(socket) => {
                socket.start = start;
                request(socket, url, start, started, initiator, limit, languages)
            }
            Self::Tls(stream) => {
                stream.sock.start = start;
                request(
                    stream.as_mut(),
                    url,
                    start,
                    started,
                    initiator,
                    limit,
                    languages,
                )
            }
        }
    }
}

struct Idle {
    origin: url::Origin,
    public: bool,
    since: Instant,
    stream: Stream,
}

/// Small per-window pool. Keep at most one idle connection to each origin.
#[derive(Default)]
pub(crate) struct Client {
    idle: Vec<Idle>,
    pub(crate) language: Language,
}

impl Client {
    pub(crate) fn new(language: Language) -> Self {
        Self {
            language,
            ..Self::default()
        }
    }

    /// Both HTTP and the document receive the same bounded system preference.
    pub(crate) fn languages(&self) -> [&'static str; 2] {
        [self.language.key(), self.language.text("en", "ru")]
    }

    pub(crate) fn fetch(&mut self, url: Url) -> io::Result<Response> {
        fetch_using(self, url, None, None, MAX_BODY, configured)
    }

    pub(crate) fn resource(&mut self, page: &Url, url: Url) -> io::Result<Response> {
        fetch_using(self, url, Some(page), None, MAX_BODY, configured)
    }

    pub(crate) fn static_file(
        &mut self,
        page: &Url,
        url: Url,
        limit: usize,
    ) -> io::Result<Response> {
        let limit = limit.min(MAX_ASSET);
        if limit == 0 {
            return Err(oversize(limit));
        }
        if page.origin() == url.origin() {
            return fetch_using(self, url, Some(page), None, limit, configured);
        }
        if !public_asset(page, &url) {
            return Err(invalid("Unsupported public asset"));
        }
        let origin = page.origin().ascii_serialization();
        fetch_using(
            self,
            url.clone(),
            Some(&url),
            Some(&origin),
            limit,
            configured,
        )
    }

    pub(super) fn exchange(
        &mut self,
        url: Url,
        start: Instant,
        config: Option<Arc<ClientConfig>>,
        initiator: Option<&str>,
        limit: Option<usize>,
    ) -> io::Result<Reply> {
        let public = initiator.is_some();
        self.idle.retain(|item| item.since.elapsed() < IDLE_FOR);
        let origin = url.origin();
        let mut saved = self
            .idle
            .iter()
            .position(|item| item.origin == origin && item.public == public)
            .map(|i| self.idle.remove(i).stream);
        let mut retried = false;
        loop {
            let reused = saved.is_some();
            let mut stream = if let Some(saved) = saved.take() {
                saved
            } else {
                Stream::open(&url, start, config.clone(), public, retried)?
            };
            let mut started = false;
            match stream.exchange(
                url.clone(),
                start,
                &mut started,
                initiator,
                limit,
                self.languages(),
            ) {
                Ok((mut reply, keep)) => {
                    if let Reply::Page(page) = &mut reply {
                        page.meta.reused = reused;
                        page.meta.retried = retried;
                    }
                    if keep {
                        if self.idle.len() >= MAX_IDLE {
                            self.idle.remove(0);
                        }
                        self.idle.push(Idle {
                            origin,
                            public,
                            since: Instant::now(),
                            stream,
                        });
                    }
                    return Ok(reply);
                }
                // A peer can hang up even on a fresh connection. Retry at
                // most once before the first response byte, retaining the
                // original deadline, TLS configuration and origin checks.
                Err(e)
                    if !retried
                        && start.elapsed() < TOTAL_TIME
                        && !started
                        && matches!(
                            e.kind(),
                            io::ErrorKind::BrokenPipe
                                | io::ErrorKind::ConnectionReset
                                | io::ErrorKind::ConnectionAborted
                                | io::ErrorKind::UnexpectedEof
                                | io::ErrorKind::NotConnected
                        ) =>
                {
                    retried = true;
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
    }
}
