use super::*;

#[test]
fn an_installed_helper_is_started_and_a_missing_one_is_offered() {
    assert_eq!(
        after_job(JobResult::Installed(true), false),
        Step::Run(Job::Start)
    );
    assert_eq!(
        after_job(JobResult::Installed(false), false),
        Step::Settle(NetMonitorStatus::NotInstalled)
    );
}

#[test]
fn a_started_helper_waits_for_its_first_snapshot() {
    assert_eq!(
        after_job(JobResult::Started(true), false),
        Step::Settle(NetMonitorStatus::Starting)
    );
    assert_eq!(
        after_job(JobResult::Started(false), false),
        Step::Settle(NetMonitorStatus::Failed)
    );
}

#[test]
fn setup_results_lead_to_the_matching_state() {
    assert_eq!(
        after_job(JobResult::Configured(SetupAction::Install, true), false),
        Step::Run(Job::Start)
    );
    assert_eq!(
        after_job(JobResult::Configured(SetupAction::Install, false), false),
        Step::Settle(NetMonitorStatus::Failed)
    );
    assert_eq!(
        after_job(JobResult::Configured(SetupAction::Uninstall, true), false),
        Step::Settle(NetMonitorStatus::NotInstalled)
    );
    // A declined removal re-reads what is installed instead of assuming.
    assert_eq!(
        after_job(JobResult::Configured(SetupAction::Uninstall, false), false),
        Step::Run(Job::Check)
    );
}

#[test]
fn jobs_show_their_own_status() {
    assert_eq!(Job::Check.status(), NetMonitorStatus::Checking);
    assert_eq!(Job::Start.status(), NetMonitorStatus::Starting);
    assert_eq!(
        Job::Setup(SetupAction::Uninstall).status(),
        NetMonitorStatus::Configuring(SetupAction::Uninstall)
    );
}

#[test]
fn a_helper_that_never_publishes_fails_after_the_timeout() {
    let start = Instant::now();
    let mut client = NetMonitorClient {
        status: NetMonitorStatus::Starting,
        start_deadline: Some(start + START_TIMEOUT),
        ..NetMonitorClient::default()
    };
    client.helper_missing(start + Duration::from_secs(1));
    assert_eq!(client.status(), NetMonitorStatus::Starting);
    client.helper_missing(start + START_TIMEOUT);
    assert_eq!(client.status(), NetMonitorStatus::Failed);
}

#[test]
fn a_helper_that_keeps_exiting_is_not_restarted_forever() {
    let mut client = NetMonitorClient {
        status: NetMonitorStatus::Running,
        restarts: MAX_RESTARTS,
        ..NetMonitorClient::default()
    };
    client.helper_missing(Instant::now());
    assert_eq!(client.status(), NetMonitorStatus::Failed);
    assert!(client.job.is_none());
}

#[test]
fn a_new_client_is_idle_and_shows_current_rates() {
    let client = NetMonitorClient::default();
    assert_eq!(client.status(), NetMonitorStatus::Idle);
    assert_eq!(client.window(), TrafficWindow::Now);
    assert_eq!(client.rows(5), []);
}

#[test]
fn a_missing_helper_is_installed_only_right_after_turning_the_list_on() {
    let install = Step::Run(Job::Setup(SetupAction::Install));
    assert_eq!(after_job(JobResult::Installed(false), true), install);
    // A removal that finished while the list was turned on again is undone.
    assert_eq!(
        after_job(JobResult::Configured(SetupAction::Uninstall, true), true),
        install
    );
    // Results that need no install are unaffected.
    assert_eq!(
        after_job(JobResult::Installed(true), true),
        Step::Run(Job::Start)
    );
    assert_eq!(
        after_job(JobResult::Started(false), true),
        Step::Settle(NetMonitorStatus::Failed)
    );
}

#[test]
fn removing_shows_as_configuring_the_uninstall() {
    assert_eq!(
        Job::Remove.status(),
        NetMonitorStatus::Configuring(SetupAction::Uninstall)
    );
}

#[test]
fn flyout_check_settles_even_when_per_app_setting_was_false() {
    let (sender, receiver) = mpsc::channel();
    sender.send(JobResult::Installed(false)).unwrap();
    let mut client = NetMonitorClient {
        status: NetMonitorStatus::Checking,
        wanted: Some(false),
        job: Some(receiver),
        ..NetMonitorClient::default()
    };
    client.finish_job(Instant::now());
    assert_eq!(client.status(), NetMonitorStatus::NotInstalled);

    let (sender, receiver) = mpsc::channel();
    sender
        .send(JobResult::Configured(SetupAction::Uninstall, true))
        .unwrap();
    client.removing = true;
    client.job = Some(receiver);
    client.finish_job(Instant::now());
    assert_eq!(client.status(), NetMonitorStatus::Idle);
    assert!(!client.removing);
}

fn identity(name: &str) -> AppIdentity {
    AppIdentity {
        name: name.to_owned(),
        exe_path: Some(format!(r"C:\Apps\{name}.exe")),
    }
}

fn read(samples: &[(u32, u64, u64)], build: Option<u64>) -> ReadDone {
    ReadDone {
        running: true,
        build,
        samples: samples.to_vec(),
        identities: samples
            .iter()
            .map(|&(pid, _, _)| identity(&format!("App{pid}")))
            .collect(),
    }
}

#[test]
fn a_background_read_updates_the_tracker_and_marks_the_monitor_running() {
    let start = Instant::now();
    let mut client = NetMonitorClient {
        status: NetMonitorStatus::Starting,
        start_deadline: Some(start + START_TIMEOUT),
        ..NetMonitorClient::default()
    };
    let (sender, receiver) = mpsc::channel();
    client.read_job = Some(receiver);
    sender
        .send(read(&[(4, 1_000, 100)], Some(build_id())))
        .unwrap();

    client.finish_read(start);
    assert_eq!(client.status(), NetMonitorStatus::Running);
    assert_eq!(client.last_read, Some(start));
    assert_eq!(client.start_deadline, None);
    // The first sample only sets the baseline.
    assert_eq!(client.rows(5), []);

    let (sender, receiver) = mpsc::channel();
    client.read_job = Some(receiver);
    let later = start + Duration::from_secs(2);
    sender
        .send(read(&[(4, 5_000, 300)], Some(build_id())))
        .unwrap();
    client.finish_read(later);
    assert_eq!(client.rows(5).len(), 1);
    assert_eq!(client.rows(5)[0].name, "App4");
}

#[test]
fn an_inconsistent_read_before_the_start_deadline_keeps_waiting() {
    let start = Instant::now();
    let mut client = NetMonitorClient {
        status: NetMonitorStatus::Starting,
        start_deadline: Some(start + START_TIMEOUT),
        ..NetMonitorClient::default()
    };
    client.apply_read(start, read(&[], None));
    assert_eq!(client.status(), NetMonitorStatus::Starting);
    assert_eq!(client.last_read, None);
}

#[test]
fn a_read_that_has_not_landed_changes_nothing() {
    let (sender, receiver) = mpsc::channel();
    let mut client = NetMonitorClient {
        status: NetMonitorStatus::Starting,
        read_job: Some(receiver),
        ..NetMonitorClient::default()
    };
    client.finish_read(Instant::now());
    assert_eq!(client.status(), NetMonitorStatus::Starting);
    assert!(client.read_job.is_some());
    drop(sender);
}

#[test]
fn a_read_worker_that_exits_without_a_result_is_forgotten() {
    let (sender, receiver) = mpsc::channel::<ReadDone>();
    drop(sender);
    let mut client = NetMonitorClient {
        read_job: Some(receiver),
        ..NetMonitorClient::default()
    };
    client.finish_read(Instant::now());
    assert!(client.read_job.is_none());
}
