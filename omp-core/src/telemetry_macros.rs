#[macro_export]
macro_rules! record_internal_error_here {
    ($code:expr, $scope:expr, $stage:expr, $operation:expr, $kind:expr, $visible:expr) => {
        $crate::telemetry::record_internal_error(
            $crate::telemetry::ErrorRecord {
                code: $code,
                scope: $crate::telemetry::ErrorScope::App,
                stage: $stage,
                operation: $operation.map(str::to_string),
                kind: $kind.map(str::to_string),
                user_visible: $visible,
            },
            file!(),
            line!(),
        );
    };
}
