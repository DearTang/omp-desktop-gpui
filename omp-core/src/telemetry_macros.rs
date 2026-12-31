#[macro_export]
macro_rules! record_internal_error_here {
    ($code:expr, $scope:expr, $stage:expr, $operation:expr, $kind:expr, $visible:expr) => {
        $crate::telemetry::record_internal_error(
            $crate::telemetry::ErrorRecord {
                code: $code,
                scope: $scope,
                stage: $stage,
                operation: $operation.map(str::to_string),
                kind: $kind.map(str::to_string),
                user_visible: $visible,
                location: None,
            },
            file!(),
            line!(),
        );
    };
}
