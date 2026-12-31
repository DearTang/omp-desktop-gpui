# UI 浮层与滚动约定

所有下拉、菜单、Popover、弹窗、可滚动列表遵守以下约定，避免选项溢出、选不到、无滚动条。

## 1. 滚动容器必须带滚动条

- 禁止裸 `overflow_y_scroll()` / `overflow_scroll()`（引擎不画滚动条）。
- 弹层 / 菜单 / 下拉 / 弹窗 body：`owning` 句柄 + `thin_scrollbar(&handle).mode(ScrollbarMode::Always).viewport_from_layout()`，放在 `relative()` 容器的 `absolute().inset_0()` 覆盖层里。
- 页面主滚动区 / 内联代码块：`overflow_y_scrollbar()`（悬停/滚动时自动显示细条）。
- 已有 `ScrollHandle` 的容器（如 `SelectList`、`command_palette`、`transcript_view`）不能用 `overflow_y_scrollbar()`（它内部另建 keyed handle，原句柄的 `scroll_to_item`/`SmoothScroll` 会失效），必须用 `thin_scrollbar(&handle)` 手动挂条，或 `ScrollableElement::scrollbar(&handle, ScrollbarAxis::Vertical)`。

## 2. 弹层内容统一限高

- `gpui_base::Positioner` 只做翻转与位置 clamp，不压缩高度。
- 弹层内容根节点必须 `max_h(min(内容上限, window.viewport_size().height - 16))`：
  - 统一用 `crate::overlay::{overlay_max_height, overlay_content_height, default_popup_height, scroll_area}`；
  - kit 组件 `MySelect` / `MyDropdown` 默认 `min(320, viewport * 0.5)`，调用点可传 `max_height` 覆盖。
- 弹层定位统一用 `FlipPopup`（`my_gpui_kit::FlipPopup`，基于 `gpui_base::Positioner::side`）：空间不足自动上下/左右翻转并贴边；禁止用只 clamp 不翻转的定位。
- 弹窗：`MyDialog` 默认 body 上限视口 70%；调用点不再写死 `body_max_height(<数字>)`。弹窗内列表用 `overlay_content_height(window, cap)` 或外层 body 滚动承接。

## 3. 归属

| 层 | 负责 |
|---|---|
| `my-gpui-kit` | `MySelect`、`MyDropdown`、`MyDialog`、`MyPopover`、`FlipPopup` 的默认限高/翻转/滚动条 |
| `desktop-gpui` | 自建 `Dropdown`、`CompactMenu`、`command_palette`、`MyPopover` 调用点、页面滚动区 |

Dialog 内嵌套下拉/菜单保持 gpui-base 的 `layer_priority` 层级规则（限制在窗口内、高于 dialog，不被 dialog 裁剪）。

## 4. 门禁

`node scripts/check-ui-scroll.mjs` 检查裸 `overflow_y_scroll()` 与写死的 `body_max_height(<数字>)`，接入 `npm run test:scripts` 与 CI。
