# 仅供工作台使用的分配配置

`gpu-alloc/` 来自 crates.io 的 `gpu-alloc 0.6.0`（包 SHA256 `fbcd2dba93594b227a1f57ee09b8b9da8892c34d55aa332e034a228d0fe6a171`，上游 `zakarumych/gpu-alloc@84ca166ba69b95b69f36c2cb3b0160a6c4efa90a`，MIT OR Apache-2.0）。Blade 0.7 的 Vulkan 后端直接调用 `Config::i_am_prototyping()`，没有传入参数的公共接口。分支只在 `src/config.rs` 调小这一档的块大小/阈值；没有改动分配、释放或映射算法，也不修改用户的 Cargo 缓存。除该文件外可直接与上游 crate 的 `src/` 对比。

在 Intel 核显上，较大的预留块会计入 cgroup 的 `shmem` 而不会全部反映在进程 RSS 中。用小档位而不是排除这部分内存。该设置不会影响 Babry 原生编辑器或系统里别的 GPUI 应用。升级 GPUI/Blade 时需重新跑两种后端的严格限额验收；若上游提供配置接口，应移除此本地补丁。
