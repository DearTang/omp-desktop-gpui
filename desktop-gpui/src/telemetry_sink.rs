//! 把 omp-core 的遥测接收端接到桌面进程的运行宿主上。

use std::sync::Arc;

use omp_core::host::{AppDirs, RuntimeHost};
use omp_core::telemetry::{NullTelemetry, TelemetrySink};
use omp_core::telemetry_client::{self, TelemetryService};

/// 仅在编译期配置了合法采集端时启动后台遥测线程；否则安装空接收端。
pub fn install(dirs: &AppDirs, host: RuntimeHost) -> RuntimeHost {
    if telemetry_client::is_configured() {
        let sink: Arc<dyn TelemetrySink> =
            TelemetryService::start(dirs.clone(), crate::APP_VERSION);
        host.with_telemetry(sink)
    } else {
        host.with_telemetry(Arc::new(NullTelemetry))
    }
}
