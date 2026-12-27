//! User-requested, uncached throughput probes. An idle UI cannot extend
//! the measurement after the network owner has already received a result.
use super::{Address, FetchDns, FetchProgress, NetworkStack, Scope};
use orbita_web::network::{MeasureProgress, TransferSample};

impl Scope {
    pub(super) fn measurement(&self, bytes: usize, now: u64) -> Option<TransferSample> {
        let Self::Measure { started, first } = *self else {
            return None;
        };
        Some(TransferSample {
            bytes,
            elapsed_ms: now.saturating_sub(started),
            first_body_ms: first.unwrap_or(now).saturating_sub(started),
        })
    }
}

impl NetworkStack {
    /// Start a download without caching, accumulating, or decoding the body.
    /// Elapsed time includes DNS, TCP, TLS and any permitted redirects.
    /// Pass the resulting ticket to fetch_measure_poll or fetch_cancel.
    pub fn fetch_measure(
        &mut self,
        url: &str,
        dns: impl Into<FetchDns>,
    ) -> Result<u64, &'static str> {
        let upgraded = self.fetch.hsts.initial(url, self.tcp_now, None)?;
        let url = upgraded.as_ref().map_or(url, Address::as_str);
        self.fetch_with_scope(
            url,
            dns.into(),
            Scope::Measure {
                started: self.tcp_now,
                first: None,
            },
            None,
            None,
        )
    }

    /// Take one progress sample. Only the complete final hop contributes
    /// payload bytes. Zero-length or instantaneous samples have no rate.
    pub fn fetch_measure_poll(&mut self, ticket: u64) -> Result<MeasureProgress, &'static str> {
        match self.fetch_poll(ticket)? {
            FetchProgress::Receiving { received, total } => {
                let sample = self
                    .fetch
                    .jobs
                    .iter()
                    .find(|job| job.ticket == ticket)
                    .and_then(|job| job.scope.measurement(received, self.tcp_now))
                    .ok_or("Замер не найден")?;
                Ok(MeasureProgress::Receiving {
                    received,
                    total,
                    elapsed_ms: sample.elapsed_ms,
                })
            }
            FetchProgress::Complete {
                status: 200,
                content_range: None,
                measurement: Some(sample),
                wire_length,
                ..
            } if wire_length.is_none_or(|n| n == sample.bytes) => {
                Ok(MeasureProgress::Complete(sample))
            }
            _ => Err("Неполный ответ при замере скорости"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{decode::Decoder, tests::request};
    use super::*;
    const URL: &str = "http://localhost:8080/speed";

    #[test]
    fn large_fixed_chunked_and_incomplete_transfers_do_not_allocate_bodies() {
        let payload = [0x55; 16384];
        let count = 640;
        for chunked in [false, true] {
            let mut reader = Decoder::default();
            reader.measure();
            let headers = if chunked {
                "Transfer-Encoding: chunked\r\n\r\na00000\r\n"
            } else {
                "Content-Length: 10485760\r\n\r\n"
            };
            assert!(!reader.feed(b"HTTP/1.1 200 OK\r\n", false).unwrap());
            assert!(!reader.feed(headers.as_bytes(), false).unwrap());
            for i in 1..=count {
                assert_eq!(
                    reader.feed(&payload, false).unwrap(),
                    !chunked && i == count
                );
                assert_eq!(reader.received(), i * payload.len());
                assert_eq!(reader.body.capacity(), 0);
            }
            if chunked {
                assert!(reader.feed(b"\r\n0\r\n\r\n", true).unwrap());
            }
            assert_eq!(reader.received(), 10 << 20);
        }
        let mut ordinary = Decoder::default();
        assert!(
            ordinary
                .feed(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 10485760\r\n\r\n",
                    false
                )
                .is_err()
        );
        for response in [
            "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nx",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n",
            "HTTP/1.1 200 OK\r\n\r\nclose",
            "HTTP/1.1 404 Missing\r\nContent-Length: 2\r\n\r\nno",
            "HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nab",
        ] {
            let mut reader = Decoder::default();
            reader.measure();
            assert!(reader.feed(response.as_bytes(), true).is_err());
            assert_eq!(reader.body.capacity(), 0);
        }
    }

    #[test]
    fn counts_encoded_bytes_without_inflating_or_waiting_for_ui() {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        net.tcp_now = 200;
        let id = net.fetch_measure(URL, None).unwrap();
        let peer = request(&mut net, listener, id, "/speed");
        net.tcp_now = 270;
        assert!(net.tcp_send(
            peer,
            b"HTTP/1.1 200 OK\r\nContent-Encoding: br\r\nContent-Length: 13\r\n\r\n\x5b\xff\x7f"
        ));
        net.tcp_pump();
        assert_eq!(
            net.fetch_measure_poll(id),
            Ok(MeasureProgress::Receiving {
                received: 3,
                total: Some(13),
                elapsed_ms: 70,
            })
        );
        assert!(net.tcp_send(peer, &[1, 64, 34, 44, 30, 11, 36, 247, 46]));
        net.tcp_pump();
        net.tcp_now = 300;
        assert!(!net.service_downloads());
        assert!(net.tcp_send(peer, &[0]));
        net.tcp_pump();
        net.tcp_now = 320;
        assert!(net.service_downloads());
        net.tcp_now = 1320;
        assert_eq!(
            net.fetch_measure_poll(id),
            Ok(MeasureProgress::Complete(TransferSample {
                bytes: 13,
                elapsed_ms: 120,
                first_body_ms: 70,
            }))
        );
        assert!(net.fetch_measure_poll(id).is_err());
    }

    #[test]
    fn redirect_resets_body_count_preserves_timer_and_never_uses_cache() {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        net.tcp_now = 200;
        let id = net.fetch_measure(URL, None).unwrap();
        let peer = request(&mut net, listener, id, "/speed");
        assert!(net.tcp_send(
            peer,
            b"HTTP/1.1 302 Found\r\nLocation: /sample\r\nContent-Length: 4\r\n\r\nnext"
        ));
        net.tcp_pump();
        net.tcp_now = 210;
        assert_eq!(
            net.fetch_measure_poll(id),
            Ok(MeasureProgress::Receiving {
                received: 0,
                total: None,
                elapsed_ms: 10,
            })
        );
        let peer = request(&mut net, listener, id, "/sample");
        assert!(net.tcp_send(peer, b"HTTP/1.1 200 OK\r\nCache-Control: max-age=3600\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n"));
        net.tcp_pump();
        net.tcp_now = 300;
        let FetchProgress::Complete {
            body, measurement, ..
        } = net.fetch_poll(id).unwrap()
        else {
            panic!()
        };
        assert_eq!(body.capacity(), 0);
        assert_eq!(
            measurement,
            Some(TransferSample {
                bytes: 3,
                elapsed_ms: 100,
                first_body_ms: 100
            })
        );
        let again = net
            .fetch_measure("http://localhost:8080/sample", None)
            .unwrap();
        request(&mut net, listener, again, "/sample");
        net.fetch_cancel(again);
        assert!(net.fetch_measure_poll(again).is_err());
    }
}
