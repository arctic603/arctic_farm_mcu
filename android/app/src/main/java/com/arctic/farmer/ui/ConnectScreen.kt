package com.arctic.farmer.ui

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.arctic.farmer.ConnState
import com.arctic.farmer.UiState

/** 连接页：三步提示 + 地址 + 连接/断开 + 演示模式 + 回放（开发调试）。 */
@Composable
fun ConnectScreen(
    s: UiState,
    onConnect: (String) -> Unit,
    onDisconnect: () -> Unit,
    onDemo: (Boolean) -> Unit,
    onReplay: (Uri) -> Unit,
) {
    var host by rememberSaveable { mutableStateOf(s.host) }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) onReplay(uri)
    }
    val busy = s.conn == ConnState.CONNECTED || s.conn == ConnState.CONNECTING

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
    ) {
        Text("连接车辆诊断器", fontSize = 18.sp, fontWeight = FontWeight.Bold)
        Spacer(Modifier.height(10.dp))
        Surface(
            shape = RoundedCornerShape(18.dp),
            color = MaterialTheme.colorScheme.surface,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(16.dp)) {
                StepRow("1", "打开车辆电源，再给诊断器通电")
                Spacer(Modifier.height(10.dp))
                StepRow("2", "手机 WLAN 连接诊断器发出的热点（例如 Arctic603-xxxx）")
                Spacer(Modifier.height(10.dp))
                StepRow("3", "点下面的「连接」按钮")
            }
        }

        Spacer(Modifier.height(16.dp))
        OutlinedTextField(
            value = host,
            onValueChange = { host = it },
            label = { Text("设备地址") },
            supportingText = { Text("默认 192.168.4.1:9000，一般不用改", fontSize = 12.sp) },
            singleLine = true,
            textStyle = TextStyle(fontSize = 15.sp),
            enabled = !busy,
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(14.dp),
        )

        Spacer(Modifier.height(10.dp))
        Button(
            onClick = { if (busy) onDisconnect() else onConnect(host) },
            modifier = Modifier
                .fillMaxWidth()
                .height(52.dp),
            shape = RoundedCornerShape(14.dp),
        ) {
            Text(if (busy) "断开" else "连接", fontSize = 17.sp, fontWeight = FontWeight.Bold)
        }

        if (s.connNote.isNotEmpty()) {
            Spacer(Modifier.height(8.dp))
            Text(
                text = s.connNote,
                fontSize = 12.sp,
                color = if (s.conn == ConnState.CONNECTED) {
                    MaterialTheme.colorScheme.onSurfaceVariant
                } else {
                    Palette.Warn
                },
            )
        }

        Spacer(Modifier.height(20.dp))
        HorizontalDivider(color = MaterialTheme.colorScheme.outline)
        Spacer(Modifier.height(14.dp))

        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text("演示模式", fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                Text(
                    text = "不连接设备，用模拟数据展示界面",
                    fontSize = 12.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Switch(checked = s.demo, onCheckedChange = onDemo)
        }

        Spacer(Modifier.height(6.dp))
        TextButton(onClick = { picker.launch(arrayOf("*/*")) }) {
            Text("从录像文件回放（开发调试）", fontSize = 13.sp)
        }
        if (s.replayNote.isNotEmpty()) {
            Text(
                text = s.replayNote,
                fontSize = 12.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        Spacer(Modifier.height(28.dp))
        Text(
            text = "农机助手 v0.1.0",
            fontSize = 12.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun StepRow(no: String, text: String) {
    Row(verticalAlignment = Alignment.Top) {
        Box(
            modifier = Modifier
                .size(22.dp)
                .clip(CircleShape)
                .background(MaterialTheme.colorScheme.primaryContainer),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = no,
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold,
                color = MaterialTheme.colorScheme.onPrimaryContainer,
            )
        }
        Spacer(Modifier.width(10.dp))
        Text(
            text = text,
            fontSize = 14.sp,
            lineHeight = 20.sp,
            modifier = Modifier.padding(top = 2.dp),
        )
    }
}
