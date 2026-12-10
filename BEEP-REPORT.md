# HyperFold + BEEP

基线来自 [HyperFold 上游](https://github.com/jjllzhang/hyperfold/tree/de2eacefd3d39c38ad9f478aa09602e99240a944)。本地实验代码位于独立的 `hyperfold-beep/` checkout。Goldilocks 用上游固定的 Plonky3 三次扩域 $X^3-X-1$。

## 查询数

下表为 Goldilocks、码率 1/2、HFC 使用 RS 底码的六档对照。每个 HFC 单元格为上游 → BEEP。全层 RS 采用同一 Johnson 标定。完整 CSV 另含上游 QA 底码、Mersenne127、1/4 码率与各 arity，共 180 行。

| log₂ K | HFC r=2 | HFC r=4 | HFC r=8 | 全层 RS + BEEP |
|---:|---:|---:|---:|---:|
| 20 | 578 → 386 | 367 → 245 | 333 → 222 | 205 |
| 22 | 645 → 431 | 376 → 251 | 338 → 225 | 205 |
| 24 | 723 → 482 | 387 → 258 | 344 → 229 | 205 |
| 26 | 813 → 542 | 398 → 265 | 342 → 228 | 205 |
| 28 | 918 → 612 | 410 → 274 | 348 → 232 | 205 |
| 30 | 1040 → 694 | 423 → 282 | 355 → 237 | 205 |

## 半码率 2²⁶ 实测

| r | 方案 | 查询 | Commit (s) | Open (s) | Prover (s) | Verify 中位/P95 (ms) | 总证明 (B) |
|---:|---|---:|---:|---:|---:|---:|---:|
| 8 | 原 HFC（RS 底码） | 342 | 0.633 | 2.185 | 2.818 | 7.127 / 7.216 | 784,535 |
| 8 | HFC + BEEP | 228 | 0.631 | 2.554 | 3.184 | 5.704 / 5.745 | 555,464 |
| 8 | 全层 RS + BEEP | 205 | 0.664 | 2.568 | 3.232 | 5.356 / 5.417 | 505,025 |
| 4 | 原 HFC（RS 底码） | 398 | 0.894 | 2.730 | 3.620 | 11.603 / 11.815 | 1,121,600 |
| 4 | HFC + BEEP | 265 | 0.904 | 3.112 | 4.016 | 8.499 / 8.760 | 796,194 |
| 4 | 全层 RS + BEEP | 205 | 0.938 | 3.107 | 4.039 | 6.935 / 7.015 | 640,831 |

$r=8$ 的 HFC 加 BEEP 后少 114 次查询，证明减少 29.2%，完整 Verify 降低 20.0%，Prover 增加 13.0%。换成全层 RS 后，相对 HFC + BEEP 的证明再小 9.1%，Verify 再低 6.1%，Prover 增加 1.5%。

原 HFC 和 HFC + BEEP 在每一个样本下生成相同的首层 Merkle 根。三种配置的求值字节逐样本一致。

## 协议和查询预算

- 保留上游的 HFC 成束 Merkle 布局、局部解混合、查询路径投影和压缩认证。原协议的单个承诺 OOD 和旧 proof 格式可走原入口。实验入口在承诺根之后抽取 2 个独立 MLE 绑定点，并在开放声明前固定回答。
- 对每个宏轮的每次二折，在折叠挑战之前抽取 4 个独立 MLE 点。两半在相同 4 个点回答，prover 在一次扫描中同时计算这 8 项和原二次 sumcheck 多项式。verifier 检查 $h(0)+h(1)=\mu$，接着抽取 $\alpha$，最后独立抽取 5 个系数，将 $h(\alpha)$ 和 4 个已折叠指纹批到下一轮的线性约束。verifier 只携带带系数的 MLE 点，最后用短表核对批入的所有约束。BEEP 承诺和 proof 都有独立类型，公开参数 ID 绑定 BEEP 域标签与查询数。
- 宏轮边界使用 HyperFold 的原投影抽查。BEEP Construction 4.1 用于宏轮内的二折，宏轮之间采用 Remark 4.4 所述的 verifier 直接检查折叠坐标。首层路径质量均匀。每次转换先按折叠相等与否保留或去掉原质量，再向下投影。每层位置质量至多 $1/n$。如果下一层近码字的完整行在质量至少 $\beta$ 的集合上匹配，向上拉回时，所有存活路径经过的旧折叠坐标也匹配同一个见证。这个权重约束使 Appendix A 的局部论证可沿路径组合。加权匹配集合的大小至少 $\lceil \beta n\rceil$，所以 pretender 集、二次多项式失配及批处理所涉及的候选列表，都可用原来非加权 Johnson 列表上界控制。终局若无满足批处理约束且质量至少 $\beta$ 的见证，则每条独立投影路径的通过概率小于 $\beta$，共抽 $Q$ 条。 [BEEP 原文，Construction 4.1、Theorem 4.3、Remark 4.4 与 Appendix A](https://opencryptology.org/2026/2930/versions/20261124T175555Z.pdf)
- HFC 从上游证书导入整个递归码链的相对距离下界 $\Delta$ 及坏 Setup 预算。全层 RS 用 radix-$r$ Fourier 混合以及 $\omega_n^{ja}$ 对角项，配合底层系数型 RS。将消息的宏轮 radix-$r$ 数字反序解释为系数指数后，编码等价于在 $n$ 次单位根上求值。测试按此指数排列用 Horner 逐坐标核验。全层 RS 使用精确 MDS 子码距离，Goldilocks 有足够的单位根。
- 取 $\beta=\lceil 2^{48}\sqrt{1-\Delta}\rceil/2^{48}+2^{-18}$。因而半径 $1-\beta$ 严格位于 Johnson 半径 $1-\sqrt{1-\Delta}$ 内。每个块按整数距离 $R_i=\lfloor (1-\beta)n_i\rfloor$ 计算列表上界 $L_i$。四点零规避误差用 $(\ell/|E|)^4$，其中 $\ell$ 是该次二折半消息的变量数。每次二折分别累加 $(|E|L_i)^3(\ell/|E|)^4/(R_i+1)^2$、$(R_i+1+2L_i)/|E|$、$L_i/|E|$。总账另外计入承诺双点碰撞、初始随机批处理、坏 Setup 以及 $\beta^Q$。
- 报告的 $Q$ 同时满足总交互式误差 $\le 2^{-100}$ 和上游只分给查询项的预算 $\beta^Q\le 2^{-102}$。脚本还导出只要求总误差 $\le 2^{-100}$ 时的最小 $Q$。全部门槛用有理数核验。没有使用 PoW。列表半径和错误界是交互模型参数，公开种子、Merkle、Fiat–Shamir 编译和适用性审计另行处理。

## 实测口径

每个配置在 $2^{20}$ 预热一笔，在 $2^{26}$ 用 3 个配对样本各跑一笔。三种配置共用消息、开放点和固定 Setup 种子，逐字节核对求值。每个 arity 内按种子 601 随机排列。Prover 固定 32 个物理核，$r=8$ 用 32–63，$r=4$ 用 64–95。组内 verifier 固定到第一个物理核，两个 arity 在不同 NUMA 节点并行运行。

Prover 为 Commit + Open，求值计入 Open。Setup、释放 forward 表、序列化和磁盘读取分列。证明大小取实际序列化的承诺与 opening 之和。每份证明落盘读取后，同进程的专用单线程 verifier 重放，包含承诺与 proof 的规范解码、transcript、Merkle 和最终代数检查。公开参数复用。每份 verifier 预热 5 次，再计 30 次。表中 Verify 的中位数与 P95 分别来自同组 90 次样本。源码版本、CPU 指令集与构建选项见环境记录。离线构建复用了已缓存的上游固定 Plonky3 revision。

## 复现

```sh
python3 scripts/beep_queries.py --out results/beep/queries.csv
RUSTFLAGS='-C target-cpu=native' cargo build --locked --release --bin beep_bench
cargo test --locked
python3 scripts/bench_beep.py run --r 8 --out results/beep/r8 &
r8=$!
python3 scripts/bench_beep.py run --r 4 --cpus 64-95 --verify-cpu 64 --out results/beep/r4 &
r4=$!
wait "$r8" && wait "$r4"
python3 scripts/bench_beep.py summarize --out results/beep/r8
python3 scripts/bench_beep.py summarize --out results/beep/r4
```

[180 行参数和误差账](results/beep/queries.csv) · [r=8 原始样本](results/beep/r8/samples.csv) · [r=4 原始样本](results/beep/r4/samples.csv) · [测试日志](results/beep/tests.log) · [环境](results/beep/environment.txt)
