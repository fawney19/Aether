use super::*;

#[test]
fn parses_socket_inode_targets() {
    assert_eq!(parse_socket_inode("socket:[12345]"), Some(12345));
    assert_eq!(parse_socket_inode("anon_inode:[eventpoll]"), None);
    assert_eq!(parse_socket_inode("socket:12345"), None);
}

#[test]
fn parses_linux_tcp_table_state_counts() {
    let raw = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000   501        0 111 1 0000000000000000 100 0 0 10 0
   1: 0100007F:9C40 0100007F:1F90 01 00000000:00000000 00:00000000 00000000   501        0 222 1 0000000000000000 20 4 30 10 -1
   2: 0100007F:9C41 0100007F:1F90 08 00000000:00000000 00:00000000 00000000   501        0 333 1 0000000000000000 20 4 30 10 -1
";
    let mut inodes = HashSet::new();
    inodes.insert(111);
    inodes.insert(333);
    let mut snapshot = SocketSnapshot::default();

    observe_linux_tcp_table(raw, &inodes, &mut snapshot);

    assert_eq!(snapshot.host_tcp.total, 3);
    assert_eq!(snapshot.host_tcp.listen, 1);
    assert_eq!(snapshot.host_tcp.established, 1);
    assert_eq!(snapshot.host_tcp.close_wait, 1);
    assert_eq!(snapshot.process_tcp.total, 2);
    assert_eq!(snapshot.process_tcp.listen, 1);
    assert_eq!(snapshot.process_tcp.close_wait, 1);
}

#[test]
fn parses_linux_network_drop_totals() {
    let raw = "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 100 1 0 2 0 0 0 0 200 2 0 3 0 0 0 0
  eth0: 300 3 0 5 0 0 0 0 400 4 0 7 0 0 0 0
";

    let totals = parse_linux_network_drop_totals(raw);

    assert_eq!(totals.receive_dropped_total, 7);
    assert_eq!(totals.transmit_dropped_total, 10);
}

#[test]
fn process_resource_monitor_renders_gateway_metrics() {
    let samples = GatewayProcessResourceMonitor::new().metric_samples();
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_process_memory_bytes"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_process_open_fds"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_process_fd_usage_basis_points"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_process_threads"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_process_socket_fds"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "gateway_network_observability_available"));
}

#[cfg(target_os = "linux")]
#[test]
fn parses_linux_process_thread_count() {
    let raw = "\
Name:\taether-gateway
State:\tS (sleeping)
Threads:\t42
";

    assert_eq!(parse_linux_process_thread_count(raw), Some(42));
    assert_eq!(parse_linux_process_thread_count("Name:\ttest\n"), None);
}
