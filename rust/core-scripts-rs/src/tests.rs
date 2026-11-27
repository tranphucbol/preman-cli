//! Port of `scripts/tests.ts`: what a `pm.test` produced, and how to add them up.

use crate::chain::ScriptOrigin;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestStatus {
    Passed,
    Failed,
    Skipped,
}

impl TestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// One `pm.test` (`TestResult`); `error` is the assertion message of a failed test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestResult {
    pub name: String,
    pub status: TestStatus,
    pub error: Option<String>,
    pub origin: ScriptOrigin,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TestSummary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
}

/// `countTests`.
pub fn count_tests(tests: &[TestResult]) -> TestSummary {
    let count = |status| tests.iter().filter(|test| test.status == status).count();
    TestSummary {
        total: tests.len(),
        passed: count(TestStatus::Passed),
        failed: count(TestStatus::Failed),
        skipped: count(TestStatus::Skipped),
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    fn result(status: TestStatus) -> TestResult {
        TestResult {
            name: status.as_str().into(),
            status,
            error: None,
            origin: ScriptOrigin::request(),
        }
    }

    #[test]
    fn given_mixed_results_when_counted_then_each_status_is_tallied() {
        let tests = [
            result(TestStatus::Passed),
            result(TestStatus::Failed),
            result(TestStatus::Passed),
            result(TestStatus::Skipped),
        ];
        let summary = TestSummary {
            total: 4,
            passed: 2,
            failed: 1,
            skipped: 1,
        };
        assert_eq!(count_tests(&tests), summary);
        assert_eq!(count_tests(&[]), TestSummary::default());
    }
}
