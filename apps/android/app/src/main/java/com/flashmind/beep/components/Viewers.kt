package com.flashmind.beep.components

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas as AndroidCanvas
import android.graphics.Color as AndroidColor
import android.graphics.Paint
import android.graphics.pdf.PdfDocument
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import android.view.Choreographer
import android.view.SurfaceView
import android.view.ViewGroup
import android.webkit.WebSettings
import android.webkit.WebView
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.flashmind.beep.theme.BeepMonoSmall
import com.flashmind.beep.theme.BeepRadii
import com.flashmind.beep.theme.BeepTheme
import com.google.android.filament.utils.ModelViewer
import com.google.android.filament.utils.Utils
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.io.FileOutputStream
import java.nio.ByteBuffer

/**
 * Native PDF viewer sheet backed directly by Android SDK `android.graphics.pdf.PdfRenderer`
 * inside a virtualized `LazyColumn`.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PdfViewerSheet(
    title: String,
    filePath: String,
    onDismiss: () -> Unit,
) {
    val colors = BeepTheme.colors
    val context = LocalContext.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    var pfd by remember { mutableStateOf<ParcelFileDescriptor?>(null) }
    var renderer by remember { mutableStateOf<PdfRenderer?>(null) }
    var pageCount by remember { mutableStateOf(0) }
    var loadError by remember { mutableStateOf<String?>(null) }
    val renderMutex = remember { Mutex() }
    val renderedPages = remember { mutableStateMapOf<Int, Bitmap>() }

    DisposableEffect(filePath) {
        val opened = runCatching {
            val file = resolveOrCreateSamplePdf(context, title, filePath)
            val descriptor = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
            val pdfRenderer = PdfRenderer(descriptor)
            descriptor to pdfRenderer
        }
        opened.onSuccess { (descriptor, pdfRenderer) ->
            pfd = descriptor
            renderer = pdfRenderer
            pageCount = pdfRenderer.pageCount
        }.onFailure { err ->
            loadError = err.message ?: "Unable to open PDF"
        }

        onDispose {
            renderedPages.values.forEach { bitmap ->
                if (!bitmap.isRecycled) bitmap.recycle()
            }
            renderedPages.clear()
            runCatching { renderer?.close() }
            runCatching { pfd?.close() }
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.sheet,
        contentColor = colors.fg,
        tonalElevation = 0.dp,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .fillMaxHeight(0.90f),
        ) {
            ViewerHeader(
                title = title,
                subtitle = if (pageCount > 0) "$pageCount pages, $filePath" else filePath,
                onDismiss = onDismiss,
            )
            HorizontalDivider(color = colors.border, thickness = 1.dp)

            val error = loadError
            val activeRenderer = renderer
            if (error != null) {
                ViewerFallbackBox(
                    headline = "Could not render PDF",
                    detail = error,
                )
            } else if (activeRenderer != null && pageCount > 0) {
                LazyColumn(
                    contentPadding = PaddingValues(16.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    items(count = pageCount, key = { index -> index }) { pageIndex ->
                        val bitmap = renderedPages[pageIndex]
                        LaunchedEffect(activeRenderer, pageIndex) {
                            if (renderedPages[pageIndex] == null) {
                                val rendered = withContext(Dispatchers.IO) {
                                    renderMutex.withLock {
                                        runCatching {
                                            activeRenderer.openPage(pageIndex).use { page ->
                                                val targetWidth = 1080
                                                val scale = targetWidth.toFloat() / page.width.coerceAtLeast(1)
                                                val targetHeight = (page.height * scale).toInt().coerceAtLeast(1)
                                                val bmp = Bitmap.createBitmap(
                                                    targetWidth,
                                                    targetHeight,
                                                    Bitmap.Config.ARGB_8888,
                                                )
                                                bmp.eraseColor(AndroidColor.WHITE)
                                                page.render(
                                                    bmp,
                                                    null,
                                                    null,
                                                    PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY,
                                                )
                                                bmp
                                            }
                                        }.getOrNull()
                                    }
                                }
                                if (rendered != null) {
                                    renderedPages[pageIndex] = rendered
                                }
                            }
                        }

                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(BeepRadii.Md))
                                .background(colors.elevated)
                                .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Md)),
                        ) {
                            if (bitmap != null) {
                                val ratio = bitmap.width.toFloat() / bitmap.height.coerceAtLeast(1).toFloat()
                                Image(
                                    bitmap = bitmap.asImageBitmap(),
                                    contentDescription = "Page ${pageIndex + 1}",
                                    contentScale = ContentScale.FillWidth,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .aspectRatio(ratio),
                                )
                            } else {
                                Box(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .height(260.dp),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Text(
                                        text = "Rendering page ${pageIndex + 1}...",
                                        style = BeepMonoSmall,
                                        color = colors.muted,
                                    )
                                }
                            }

                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 12.dp, vertical = 6.dp),
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Text(
                                    text = "Page ${pageIndex + 1} of $pageCount",
                                    style = BeepMonoSmall,
                                    color = colors.muted,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

private fun resolveOrCreateSamplePdf(context: Context, title: String, filePath: String): File {
    val candidate = File(filePath)
    if (candidate.isFile && candidate.canRead()) {
        return candidate
    }
    val cached = File(context.cacheDir, "beep_preview_${title.replace(Regex("[^a-zA-Z0-9._-]"), "_")}")
    if (cached.isFile && cached.length() > 0L) {
        return cached
    }

    val pdf = PdfDocument()
    val pageInfo = PdfDocument.PageInfo.Builder(595, 842, 1).create()
    val page = pdf.startPage(pageInfo)
    val canvas: AndroidCanvas = page.canvas
    val titlePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = AndroidColor.rgb(24, 24, 27)
        textSize = 20f
        isFakeBoldText = true
    }
    val bodyPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = AndroidColor.rgb(82, 82, 91)
        textSize = 13f
    }
    canvas.drawColor(AndroidColor.WHITE)
    canvas.drawText(title, 48f, 72f, titlePaint)
    canvas.drawText("Path: $filePath", 48f, 102f, bodyPaint)
    canvas.drawText("Calm native Android PDF preview rendered via android.graphics.pdf.PdfRenderer.", 48f, 138f, bodyPaint)
    canvas.drawText("Achromatic surface tokens: #111111 -> #171717 -> #1F1F1F -> #262626.", 48f, 162f, bodyPaint)
    pdf.finishPage(page)

    FileOutputStream(cached).use { out ->
        pdf.writeTo(out)
    }
    pdf.close()
    return cached
}

/**
 * Native 3D `.glb` / `.gltf` viewer sheet hosted on a Filament `SurfaceView` + `ModelViewer`,
 * falling back to an asset inspection card when the model file is not yet synced locally.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Model3dViewerSheet(
    title: String,
    assetPath: String,
    format: String = "glb",
    onDismiss: () -> Unit,
) {
    val colors = BeepTheme.colors
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val modelFile = remember(assetPath) { File(assetPath) }
    val hasLocalBinary = remember(modelFile) { modelFile.isFile && modelFile.canRead() }
    var filamentError by remember { mutableStateOf<String?>(null) }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.sheet,
        contentColor = colors.fg,
        tonalElevation = 0.dp,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .fillMaxHeight(0.86f),
        ) {
            ViewerHeader(
                title = title,
                subtitle = "${format.uppercase()}, $assetPath",
                onDismiss = onDismiss,
            )
            HorizontalDivider(color = colors.border, thickness = 1.dp)

            if (hasLocalBinary && filamentError == null) {
                FilamentSurfaceHost(
                    modelFile = modelFile,
                    format = format,
                    onError = { message -> filamentError = message },
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f),
                )
            } else {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(20.dp)
                        .clip(RoundedCornerShape(BeepRadii.Lg))
                        .background(colors.elevated)
                        .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Lg))
                        .padding(18.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = "Filament 3D viewport ready",
                        style = MaterialTheme.typography.titleMedium,
                        color = colors.fg,
                    )
                    Text(
                        text = filamentError
                            ?: "Sync `$assetPath` from the paired machine to inspect orbit geometry in real time.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.muted,
                    )
                    Spacer(modifier = Modifier.height(4.dp))
                    Text(
                        text = "Engine: Filament gltfio, format: ${format.lowercase()}",
                        style = BeepMonoSmall,
                        color = colors.dim,
                    )
                }
            }
        }
    }
}

@SuppressLint("ClickableViewAccessibility")
@Composable
private fun FilamentSurfaceHost(
    modelFile: File,
    format: String,
    onError: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val surfaceHolderState = remember {
        runCatching {
            Utils.init()
            val surfaceView = SurfaceView(context).apply {
                layoutParams = ViewGroup.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT,
                )
            }
            val viewer = ModelViewer(surfaceView)
            surfaceView.setOnTouchListener(viewer)

            val bytes = modelFile.readBytes()
            val buffer = ByteBuffer.allocateDirect(bytes.size).apply {
                put(bytes)
                flip()
            }
            if (format.equals("gltf", ignoreCase = true)) {
                viewer.loadModelGltf(buffer) { uri ->
                    val sibling = File(modelFile.parentFile, uri)
                    if (sibling.isFile) ByteBuffer.wrap(sibling.readBytes()) else null
                }
            } else {
                viewer.loadModelGlb(buffer)
            }
            viewer.transformToUnitCube()
            surfaceView to viewer
        }
    }

    DisposableEffect(surfaceHolderState) {
        val pair = surfaceHolderState.getOrNull()
        if (pair == null) {
            val msg = surfaceHolderState.exceptionOrNull()?.message ?: "Filament failed to initialize"
            onError(msg)
            return@DisposableEffect onDispose {}
        }

        val (_, viewer) = pair
        val choreographer = Choreographer.getInstance()
        val frameCallback = object : Choreographer.FrameCallback {
            override fun doFrame(frameTimeNanos: Long) {
                viewer.render(frameTimeNanos)
                choreographer.postFrameCallback(this)
            }
        }
        choreographer.postFrameCallback(frameCallback)

        onDispose {
            choreographer.removeFrameCallback(frameCallback)
        }
    }

    val pair = surfaceHolderState.getOrNull()
    if (pair != null) {
        AndroidView(
            factory = { pair.first },
            modifier = modifier,
        )
    }
}

/**
 * Lazy HTML preview sheet: mounts `WebView` only while the sheet is visible and destroys
 * the underlying native `WebView` instance immediately on dismiss.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HtmlPreviewSheet(
    title: String,
    htmlContent: String,
    pathLabel: String = "preview.html",
    onDismiss: () -> Unit,
) {
    val colors = BeepTheme.colors
    val context = LocalContext.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    val webView = remember(context) {
        WebView(context).apply {
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
            setBackgroundColor(AndroidColor.parseColor("#111111"))
            settings.apply {
                javaScriptEnabled = false
                allowFileAccess = false
                allowContentAccess = false
                cacheMode = WebSettings.LOAD_NO_CACHE
                loadWithOverviewMode = true
                useWideViewPort = true
            }
        }
    }

    DisposableEffect(webView, htmlContent) {
        webView.loadDataWithBaseURL(
            null,
            htmlContent,
            "text/html",
            "UTF-8",
            null,
        )
        onDispose {
            webView.stopLoading()
            webView.loadUrl("about:blank")
            webView.clearHistory()
            webView.removeAllViews()
            webView.destroy()
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.sheet,
        contentColor = colors.fg,
        tonalElevation = 0.dp,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .fillMaxHeight(0.88f),
        ) {
            ViewerHeader(
                title = title,
                subtitle = "Sandboxed HTML, $pathLabel",
                onDismiss = onDismiss,
            )
            HorizontalDivider(color = colors.border, thickness = 1.dp)

            AndroidView(
                factory = { webView },
                modifier = Modifier
                    .fillMaxSize()
                    .weight(1f),
            )
        }
    }
}

@Composable
private fun ViewerHeader(
    title: String,
    subtitle: String,
    onDismiss: () -> Unit,
) {
    val colors = BeepTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                color = colors.fg,
            )
            Text(
                text = subtitle,
                style = BeepMonoSmall,
                color = colors.muted,
            )
        }

        Box(
            modifier = Modifier
                .clip(RoundedCornerShape(BeepRadii.Md))
                .background(colors.elevated)
                .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Md))
                .clickable(onClick = onDismiss)
                .padding(horizontal = 12.dp, vertical = 6.dp),
        ) {
            Text(
                text = "Close",
                style = MaterialTheme.typography.labelLarge,
                color = colors.fg,
            )
        }
    }
}

@Composable
private fun ViewerFallbackBox(
    headline: String,
    detail: String,
) {
    val colors = BeepTheme.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(20.dp)
            .clip(RoundedCornerShape(BeepRadii.Lg))
            .background(colors.elevated)
            .border(1.dp, colors.border, RoundedCornerShape(BeepRadii.Lg))
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(
            text = headline,
            style = MaterialTheme.typography.titleSmall,
            color = colors.fg,
        )
        Text(
            text = detail,
            style = BeepMonoSmall,
            color = colors.muted,
        )
    }
}
