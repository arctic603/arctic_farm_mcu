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

/* 栈顶 = RAM 末尾。F105 的 RAM 是连续的一块，没有独立的 CCM。 */
_stack_start = ORIGIN(RAM) + LENGTH(RAM);

/* ---------------------------------------------------------------------------
 * 关于栈和堆：这里**故意**不设 _stack_size / _heap_len。
 *
 * 这两个符号在 cortex-m-rt 0.7.7 的 link.x.in 里根本没有被引用，
 * 写了就是死符号（不报错、不警告、也不生效）。
 * 0.7 版本真正用的是这三个：
 *
 *   _stack_start —— 栈顶，就是上面这一行设的 RAM 末尾
 *   _stack_end   —— 栈底，链接器放在 .data/.bss/.uninit 之后
 *   __sheap      —— 堆起点，紧挨着 _stack_end 往上长
 *
 * 所以：
 *   栈大小 = _stack_start - _stack_end = RAM 总大小 - 静态数据占用
 *   堆     = _stack_end .. _stack_start（向上），栈向下，两者相向生长
 *   链接期有 ASSERT(_stack_start >= _stack_end) 兜底，
 *   真撞了会在链接时报错，不用运行时踩。
 *
 * 本固件不用 Box / Vec，堆始终是 0 字节，不需要额外处理。
 *
 * ---------------------------------------------------------------------------
 * 栈够不够？
 *
 * ⚠️ embassy-executor 0.10 不再给每个任务分配独立栈
 * （`task-arena-size-*` 那套特性在 0.10 被删掉了），所有任务都在
 * 执行器的线程栈上被 poll，也就是**共用这一块栈**，
 * 中断嵌套时也复用同一块。所以要按"最深的调用链"估：
 *
 *   静态数据（都在 .bss，占掉 RAM 但不占栈）：
 *     USART2 TX/RX 256+256  =  512 B
 *     USART3 TX/RX  64+ 64  =  128 B
 *     UART4  TX/RX  64+128  =  192 B
 *     FRAME_BUF + WIRE_BUF   = 1568 B   (522 + 1046)
 *     CMD_DEC（含 1 KB 帧缓冲）≈ 1040 B
 *     BUS_CHAN 64 × ~44 B   ≈ 2816 B
 *     小计                   ≈ 6.3 KB
 *
 *   剩下的 ~57 KB 全部当栈用，远超需要。
 *
 *   最深的调用链大概是：CAN 中断 → can_loop poll → emit_can →
 *   CanFrame::encode → link::build，局部变量最多几百字节。
 *   如果真出现 HardFault 且 PC 落在栈外，先查是不是某个任务里
 *   放了大的局部数组（比如把 522 字节的帧缓冲搬回了栈上）。
 * ---------------------------------------------------------------------------
 */