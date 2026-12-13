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
