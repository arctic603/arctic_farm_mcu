/* STM32F105RCT6 的内存布局
 *
 *   Flash : 256 KB @ 0x0800_0000
 *   SRAM  :  64 KB @ 0x2000_0000
 *
 * 向量表放在 Flash 起始处（cortex-m-rt 的 link.x 会处理）。
 * 没有 bootloader，所以应用程序就从 0x0800_0000 开始。
 */

MEMORY
{
  FLASH (rx)  : ORIGIN = 0x08000000, LENGTH = 256K
  RAM   (xrw) : ORIGIN = 0x20000000, LENGTH = 64K
}

/* 栈顶 = RAM 末尾。F105 的 RAM 是连续的一块，不用留 CCM。 */
_stack_start = ORIGIN(RAM) + LENGTH(RAM);

/* 不启用堆：整个固件里没有 Box / Vec。 */
_heap_len = 0;

/* 栈大小。
 *
 * ⚠️ embassy-executor 0.10 已经**不再**给每个任务分配独立栈
 * （`task-arena-size-*` 那套特性在 0.10 被删掉了），所有任务都在
 * 执行器的线程栈上被 poll，也就是**共用这一块栈**。
 *
 * 所以这里要按"最深的调用链"来估，不能按"主线程"来估：
 *   - 中断栈（CAN / USART 中断处理）
 *   - 任务里最大的局部变量：J1708/K 线的读缓冲 32 字节、
 *     uplink 的载荷缓冲 66 字节（帧缓冲和 SLIP 缓冲已经是 static）
 *   - 库内部调用深度（embassy 的 poll_fn 链）
 *
 * 0x2000 = 8 KB，在 64 KB RAM 上占 12.5%，留足余量。
 * 如果发现 HardFault 且 PC 落在栈外，先把这里调到 0x3000 试。
 */
_stack_size = 0x2000;