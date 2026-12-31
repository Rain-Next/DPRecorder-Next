package app.DPRecorder.Next.ui

import app.DPRecorder.Next.i18n.tr

import app.DPRecorder.Next.engine.ExportCapability
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * 「导出参数」弹窗：选择成片的分辨率与帧率。
 *
 * 渲染页点「渲染」、批量页点「开始批量渲染」时弹出；渲染页确认后直接入队，批量页确认后
 * 按同一套规格导出全部选中谱面。两项都**可以留空**：留空即默认
 * `1920x1080` · `60 FPS`（[RenderConfigData.parseExportFormat] 负责兜底），
 * 确认时把最终规格写回 `RenderConfigData` 的 `resolution` / `fps` 槽位并落盘。
 *
 * 常用档位用 [PhiSegmented] 一点即填；也可以在下方的输入框里填任意合法值
 * （分辨率写成「宽x高」，宽高需为偶数且 64~7680 × 64~4320；帧率为 1~240 的整数）。
 */
@Composable
fun ExportSpecDialog(
    onDismiss: () -> Unit,
    onConfirm: (RenderConfigData.ExportFormat) -> Unit,
) {
    val resolutionPresets = remember { listOf("1280x720", "1920x1080", "2560x1440", "3840x2160") }
    val fpsPresets = remember { listOf("30", "60", "120", "240") }
    val initial = remember { RenderConfigData.exportFormat() }
    var resText by remember { mutableStateOf(initial.resolution) }
    var fpsText by remember { mutableStateOf(initial.fps.toString()) }
    var error by remember { mutableStateOf("") }
    // 输入过程中实时预览最终规格；留空走默认值也能立刻从这行看出来。
    val preview = RenderConfigData.parseExportFormat(resText, fpsText)
    // 按设备真实编码器能力挡住必崩组合（MediaCodecList 查询较重，按规格缓存）。
    val spec = remember(preview) {
        preview?.let { RenderConfigData.exportSpec(it.width, it.height, it.fps) }
    }
    val capabilityWarning = remember(spec) {
        spec?.let {
            app.DPRecorder.Next.engine.ExportCapability.check(it.width, it.height, it.fps, it.mime)
        }
    }

    fun confirm() {
        val r = resText.trim()
        val f = fpsText.trim()
        if (r.isNotEmpty()) {
            val p = RenderConfigData.parseResolution(r)
            if (p == null) {
                error = tr("分辨率格式应为「宽x高」，如 1920x1080") +
                    tr("（宽 64~{0}，高 64~{1}）", RenderConfigData.MAX_EXPORT_WIDTH, RenderConfigData.MAX_EXPORT_HEIGHT)
                return
            }
            if (p.first % 2 != 0 || p.second % 2 != 0) {
                error = tr("宽高需为偶数（YUV420 色度半分辨率要求）")
                return
            }
        }
        if (f.isNotEmpty() && RenderConfigData.parseFps(f) == null) {
            error = tr("帧率需为 1~{0} 的整数", RenderConfigData.MAX_EXPORT_FPS)
            return
        }
        val format = RenderConfigData.parseExportFormat(r, f)
        if (format == null) {
            error = tr("参数不合法，请检查分辨率与帧率")
            return
        }
        if (capabilityWarning != null) {
            error = capabilityWarning
            return
        }
        error = ""
        onConfirm(format)
    }

    PhiDialog(
        title = tr("导出参数"),
        onDismissRequest = onDismiss,
        actions = {
            PhiDialogButton(tr("恢复默认"), {
                resText = ""
                fpsText = ""
                error = ""
            })
            PhiDialogButton(tr("取消"), onDismiss)
            PhiDialogButton(tr("开始渲染"), { confirm() }, primary = true)
        },
    ) {
        PhiDialogLine(tr("留空即默认 {0} · {1} FPS。", RenderConfigData.DEFAULT_RESOLUTION, RenderConfigData.DEFAULT_FPS))
        Spacer(Modifier.height(6.dp))

        PhiDialogLabel(tr("常用分辨率"))
        Spacer(Modifier.height(2.dp))
        PhiSegmented(
            options = resolutionPresets,
            selected = resText.trim().takeIf { it in resolutionPresets },
            onSelect = { resText = it; error = "" },
        )
        Spacer(Modifier.height(6.dp))
        PhiDialogLabel(tr("分辨率（宽x高，留空默认 1920x1080）"))
        Spacer(Modifier.height(2.dp))
        DprTextField(
            value = resText,
            onValueChange = { resText = it; error = "" },
            modifier = Modifier.fillMaxWidth(),
            placeholder = RenderConfigData.DEFAULT_RESOLUTION,
        )
        Spacer(Modifier.height(6.dp))

        PhiDialogLabel(tr("常用帧率"))
        Spacer(Modifier.height(2.dp))
        PhiSegmented(
            options = fpsPresets,
            selected = fpsText.trim().takeIf { it in fpsPresets },
            onSelect = { fpsText = it; error = "" },
        )
        Spacer(Modifier.height(6.dp))
        PhiDialogLabel(tr("帧率（FPS，留空默认 60）"))
        Spacer(Modifier.height(2.dp))
        DprTextField(
            value = fpsText,
            onValueChange = { fpsText = it; error = "" },
            modifier = Modifier.fillMaxWidth(),
            numeric = true,
            placeholder = RenderConfigData.DEFAULT_FPS,
        )
        Spacer(Modifier.height(6.dp))
        if (error.isNotEmpty()) {
            Text(error, color = Phi.Error, fontSize = 12.sp)
            if (capabilityWarning != null && spec != null) {
                val suggest = ExportCapability.suggestFps(spec.width, spec.height, spec.fps, spec.mime)
                if (suggest < spec.fps) {
                    Spacer(Modifier.height(4.dp))
                    Text(
                        tr("一键降到 {0} FPS", suggest),
                        color = Phi.Accent,
                        fontSize = 12.sp,
                        modifier = Modifier.clickable {
                            fpsText = suggest.toString()
                            error = ""
                        },
                    )
                }
            }
        } else if (preview != null) {
            Text(
                tr("将导出：{0} · {1} FPS", preview.resolution, preview.fps),
                color = Phi.TextSecondary,
                fontSize = 12.sp,
            )
        }
        Spacer(Modifier.height(2.dp))
    }
}
