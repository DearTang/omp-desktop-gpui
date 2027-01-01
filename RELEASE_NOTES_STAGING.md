## 待发布条目

baseline: v2.22.0

- 🐛 应用内自动更新失败：更新脚本去掉 DETACHED_PROCESS，等主进程真正退出后再静默安装（omp-core/src/app_update.rs）
