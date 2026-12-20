impl Opts {
    fn connect(&self, rt: &tokio::runtime::Runtime, addr: std::net::SocketAddr) {
        enum Client {
            Http1(hyper::client::conn::http1::SendRequest<BoxedBody>),
            Http2(hyper::client::conn::http2::SendRequest<BoxedBody>),
        }

        let mut client = rt.block_on(async {
            if self.http2 {
                let tcp = tokio::net::TcpStream::connect(&addr).await.unwrap();
                let io = support::TokioIo::new(tcp);
                let (tx, conn) = hyper::client::conn::http2::Builder::new(support::TokioExecutor)
                    .initial_stream_window_size(self.http2_stream_window)
                    .initial_connection_window_size(self.http2_conn_window)
                    .adaptive_window(self.http2_adaptive_window)
                    .handshake(io)
                    .await
                    .unwrap();
                tokio::spawn(conn);
                Client::Http2(tx)
            } else if self.parallel_cnt > 1 {
                todo!("http/1 parallel >1");
            } else {
                let tcp = tokio::net::TcpStream::connect(&addr).await.unwrap();
                let io = support::TokioIo::new(tcp);
                let (tx, conn) = hyper::client::conn::http1::Builder::new()
                    .handshake(io)
                    .await
                    .unwrap();
                tokio::spawn(conn);
                Client::Http1(tx)
            }
        });

        let url: hyper::Uri = format!("http://{}/hello", addr).parse().unwrap();

    }
}
