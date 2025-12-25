use wasm_bindgen::prelude::*;
use std::io::Write;
use flate2::write::ZlibEncoder;
use flate2::Compression;

#[wasm_bindgen]
pub fn init_panic_hook() {
    #[cfg(feature = "console_error_panic_hook")]
    console_error_panic_hook::set_once();
}

#[wasm_bindgen]
#[derive(Clone, Copy, PartialEq)]
pub enum OutputFormat {
    Png,
    Jpeg,
}

struct TileData {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl TileData {
    fn get_pixel(&self, local_x: u32, local_y: u32) -> [u8; 4] {
        let idx = ((local_y * self.width + local_x) * 4) as usize;
        [
            self.data[idx],
            self.data[idx + 1],
            self.data[idx + 2],
            self.data[idx + 3],
        ]
    }

    fn covers_row(&self, y: u32) -> bool {
        y >= self.y && y < self.y + self.height
    }

    fn ends_before_row(&self, y: u32) -> bool {
        self.y + self.height <= y
    }
}

/// Collects compressed data and writes IDAT chunks when buffer is large enough
struct IdatWriter {
    callback: js_sys::Function,
    buffer: Vec<u8>,
    chunk_size: usize,
}

impl IdatWriter {
    fn new(callback: js_sys::Function) -> Self {
        IdatWriter {
            callback,
            buffer: Vec::new(),
            chunk_size: 32 * 1024, // 32KB chunks
        }
    }

    fn write_data(&mut self, data: &[u8]) -> Result<(), JsValue> {
        self.buffer.extend_from_slice(data);

        // Flush when buffer is large enough
        while self.buffer.len() >= self.chunk_size {
            self.flush_chunk()?;
        }
        Ok(())
    }

    fn flush_chunk(&mut self) -> Result<(), JsValue> {
        if self.buffer.is_empty() {
            return Ok(());
        }

        let chunk_data: Vec<u8> = if self.buffer.len() > self.chunk_size {
            self.buffer.drain(..self.chunk_size).collect()
        } else {
            std::mem::take(&mut self.buffer)
        };

        self.write_idat_chunk(&chunk_data)
    }

    fn flush_all(&mut self) -> Result<(), JsValue> {
        while !self.buffer.is_empty() {
            self.flush_chunk()?;
        }
        Ok(())
    }

    fn write_idat_chunk(&self, data: &[u8]) -> Result<(), JsValue> {
        let length = data.len() as u32;
        let chunk_type = b"IDAT";

        let mut chunk = Vec::with_capacity(12 + data.len());
        chunk.extend_from_slice(&length.to_be_bytes());
        chunk.extend_from_slice(chunk_type);
        chunk.extend_from_slice(data);

        let crc = crc32fast::hash(&chunk[4..]);
        chunk.extend_from_slice(&crc.to_be_bytes());

        let array = js_sys::Uint8Array::from(chunk.as_slice());
        let this = JsValue::null();
        self.callback.call1(&this, &array)
            .map_err(|e| JsValue::from_str(&format!("Callback error: {:?}", e)))?;

        Ok(())
    }
}

impl Write for IdatWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.write_data(buf)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("{:?}", e)))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flush_all()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("{:?}", e)))
    }
}

/// Writer that streams JPEG data via callback and modifies JFIF APP0 for DPI
struct JpegCallbackWriter {
    callback: js_sys::Function,
    buffer: Vec<u8>,
    chunk_size: usize,
    dpi: u32,
    header_processed: bool,
}

impl JpegCallbackWriter {
    fn new(callback: js_sys::Function, dpi: u32) -> Self {
        JpegCallbackWriter {
            callback,
            buffer: Vec::new(),
            chunk_size: 64 * 1024, // 64KB chunks for JPEG
            dpi,
            header_processed: false,
        }
    }

    fn flush_all(&mut self) -> Result<(), JsValue> {
        if !self.buffer.is_empty() {
            let data = std::mem::take(&mut self.buffer);
            let array = js_sys::Uint8Array::from(data.as_slice());
            let this = JsValue::null();
            self.callback.call1(&this, &array)
                .map_err(|e| JsValue::from_str(&format!("Callback error: {:?}", e)))?;
        }
        Ok(())
    }

    /// Modify JFIF APP0 marker to set DPI
    fn process_jpeg_header(&mut self) -> Result<(), JsValue> {
        if self.buffer.len() < 20 {
            return Ok(()); // Not enough data yet
        }

        // Check for JPEG SOI marker (0xFF 0xD8)
        if self.buffer[0] != 0xFF || self.buffer[1] != 0xD8 {
            return Ok(()); // Not a JPEG
        }

        // Look for JFIF APP0 marker (0xFF 0xE0)
        if self.buffer.len() >= 4 && self.buffer[2] == 0xFF && self.buffer[3] == 0xE0 {
            // APP0 marker found
            let length = u16::from_be_bytes([self.buffer[4], self.buffer[5]]) as usize;

            if self.buffer.len() < 2 + 2 + length {
                return Ok(()); // Not enough data yet
            }

            // Check if it's JFIF (should have "JFIF\0" at offset 6)
            if self.buffer.len() >= 11
                && &self.buffer[6..11] == b"JFIF\0"
                && self.buffer.len() >= 20 {

                // Modify density unit and density values
                // Offset 13: density unit (1 = dots per inch, 2 = dots per cm)
                // Offset 14-15: X density (big endian u16)
                // Offset 16-17: Y density (big endian u16)
                self.buffer[13] = 1; // DPI unit
                let dpi_bytes = (self.dpi as u16).to_be_bytes();
                self.buffer[14] = dpi_bytes[0];
                self.buffer[15] = dpi_bytes[1];
                self.buffer[16] = dpi_bytes[0];
                self.buffer[17] = dpi_bytes[1];
            }
        }

        self.header_processed = true;
        Ok(())
    }
}

impl Write for JpegCallbackWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.buffer.extend_from_slice(buf);

        // Process header once when we have enough data
        if !self.header_processed && self.buffer.len() >= 20 {
            self.process_jpeg_header()
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("{:?}", e)))?;
        }

        // Flush when buffer is large enough
        while self.buffer.len() >= self.chunk_size {
            let chunk: Vec<u8> = self.buffer.drain(..self.chunk_size).collect();
            let array = js_sys::Uint8Array::from(chunk.as_slice());
            let this = JsValue::null();
            self.callback.call1(&this, &array)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("{:?}", e)))?;
        }

        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flush_all()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("{:?}", e)))
    }
}

/// PNG streaming stitcher - processes pixel rows immediately as tiles are added
/// Only keeps tiles needed for current processing in memory
/// Uses a single continuous zlib stream across all IDAT chunks
#[wasm_bindgen]
pub struct PngStreamingStitcher {
    width: u32,
    height: u32,
    dpi: u32,
    active_tiles: Vec<TileData>,
    current_row: u32,
    row_buffer: Vec<u8>,
    encoder: Option<ZlibEncoder<IdatWriter>>,
    header_written: bool,
}

#[wasm_bindgen]
impl PngStreamingStitcher {
    #[wasm_bindgen(constructor)]
    pub fn new(width: u32, height: u32, dpi: u32) -> PngStreamingStitcher {
        PngStreamingStitcher {
            width,
            height,
            dpi,
            active_tiles: Vec::new(),
            current_row: 0,
            row_buffer: vec![0u8; (width as usize) * 4],
            encoder: None,
            header_written: false,
        }
    }

    /// Initialize the encoder with the callback - must call before add_and_process
    pub fn start(&mut self, chunk_callback: js_sys::Function) -> Result<(), JsValue> {
        self.write_png_header(&chunk_callback)?;
        self.header_written = true;

        let idat_writer = IdatWriter::new(chunk_callback);
        self.encoder = Some(ZlibEncoder::new(idat_writer, Compression::fast()));

        Ok(())
    }

    /// Add tiles for a tile-row and immediately process all pixel rows covered
    pub fn add_and_process_tile_row(
        &mut self,
        tiles_info: Vec<u32>,
        pixel_data: Vec<u8>,
    ) -> Result<u32, JsValue> {
        if self.encoder.is_none() {
            return Err(JsValue::from_str("Must call start() before add_and_process_tile_row()"));
        }

        let num_tiles = tiles_info.len() / 4;
        let mut offset = 0usize;
        let mut max_bottom = 0u32;

        for i in 0..num_tiles {
            let x = tiles_info[i * 4];
            let y = tiles_info[i * 4 + 1];
            let w = tiles_info[i * 4 + 2];
            let h = tiles_info[i * 4 + 3];

            let tile_size = (w as usize) * (h as usize) * 4;
            let tile_data = pixel_data[offset..offset + tile_size].to_vec();
            offset += tile_size;

            max_bottom = max_bottom.max(y + h);

            self.active_tiles.push(TileData {
                x, y, width: w, height: h, data: tile_data
            });
        }

        self.process_rows_until(max_bottom)?;
        self.active_tiles.retain(|t| !t.ends_before_row(self.current_row));

        Ok(self.current_row)
    }

    fn process_rows_until(&mut self, until_y: u32) -> Result<(), JsValue> {
        let target_row = until_y.min(self.height);

        if self.current_row >= target_row {
            return Ok(());
        }

        for y in self.current_row..target_row {
            for x in 0..self.width {
                let pixel = self.get_pixel(x, y);
                let idx = (x as usize) * 4;
                self.row_buffer[idx] = pixel[0];
                self.row_buffer[idx + 1] = pixel[1];
                self.row_buffer[idx + 2] = pixel[2];
                self.row_buffer[idx + 3] = pixel[3];
            }

            let encoder = self.encoder.as_mut()
                .ok_or_else(|| JsValue::from_str("Encoder not initialized"))?;

            encoder.write_all(&[0])
                .map_err(|e| JsValue::from_str(&format!("Encoder write error: {}", e)))?;
            encoder.write_all(&self.row_buffer)
                .map_err(|e| JsValue::from_str(&format!("Encoder write error: {}", e)))?;
        }

        self.current_row = target_row;
        Ok(())
    }

    fn get_pixel(&self, x: u32, y: u32) -> [u8; 4] {
        for tile in self.active_tiles.iter().rev() {
            if x >= tile.x && x < tile.x + tile.width && tile.covers_row(y) {
                let local_x = x - tile.x;
                let local_y = y - tile.y;
                return tile.get_pixel(local_x, local_y);
            }
        }
        [0, 0, 0, 0]
    }

    fn write_png_header(&self, callback: &js_sys::Function) -> Result<(), JsValue> {
        let signature: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        self.write_raw_to_callback(&signature, callback)?;

        let mut ihdr_data = Vec::with_capacity(13);
        ihdr_data.extend_from_slice(&self.width.to_be_bytes());
        ihdr_data.extend_from_slice(&self.height.to_be_bytes());
        ihdr_data.push(8);
        ihdr_data.push(6);
        ihdr_data.push(0);
        ihdr_data.push(0);
        ihdr_data.push(0);

        self.write_png_chunk(b"IHDR", &ihdr_data, callback)?;

        let ppm = (self.dpi as f64 * 39.3701).round() as u32;
        let mut phys_data = Vec::with_capacity(9);
        phys_data.extend_from_slice(&ppm.to_be_bytes());
        phys_data.extend_from_slice(&ppm.to_be_bytes());
        phys_data.push(1);

        self.write_png_chunk(b"pHYs", &phys_data, callback)?;

        Ok(())
    }

    fn write_png_chunk(&self, chunk_type: &[u8; 4], data: &[u8], callback: &js_sys::Function) -> Result<(), JsValue> {
        let length = data.len() as u32;

        let mut chunk = Vec::with_capacity(12 + data.len());
        chunk.extend_from_slice(&length.to_be_bytes());
        chunk.extend_from_slice(chunk_type);
        chunk.extend_from_slice(data);

        let crc = crc32fast::hash(&chunk[4..]);
        chunk.extend_from_slice(&crc.to_be_bytes());

        self.write_raw_to_callback(&chunk, callback)
    }

    fn write_raw_to_callback(&self, data: &[u8], callback: &js_sys::Function) -> Result<(), JsValue> {
        let array = js_sys::Uint8Array::from(data);
        let this = JsValue::null();
        callback.call1(&this, &array)
            .map_err(|e| JsValue::from_str(&format!("Callback error: {:?}", e)))?;
        Ok(())
    }

    pub fn finish(&mut self, chunk_callback: &js_sys::Function) -> Result<(), JsValue> {
        if let Some(encoder) = self.encoder.take() {
            let mut idat_writer = encoder.finish()
                .map_err(|e| JsValue::from_str(&format!("Zlib finish error: {}", e)))?;
            idat_writer.flush_all()?;
        }

        self.write_png_chunk(b"IEND", &[], chunk_callback)?;
        Ok(())
    }

    pub fn memory_info(&self) -> String {
        let tiles_mem: usize = self.active_tiles.iter().map(|t| t.data.len()).sum();
        format!(
            "Active: {} tiles ({:.1} MB), Row: {}/{}",
            self.active_tiles.len(),
            tiles_mem as f64 / 1024.0 / 1024.0,
            self.current_row,
            self.height
        )
    }

    pub fn current_row(&self) -> u32 {
        self.current_row
    }

    pub fn tile_count(&self) -> usize {
        self.active_tiles.len()
    }
}

/// JPEG streaming stitcher - processes pixel rows immediately as tiles are added
/// Note: JPEG doesn't support transparency, so alpha channel is ignored
#[wasm_bindgen]
pub struct JpegStreamingStitcher {
    width: u32,
    height: u32,
    dpi: u32,
    quality: u8,
    active_tiles: Vec<TileData>,
    current_row: u32,
    // Store all RGB rows for JPEG encoding (JPEG needs all data at once for DCT)
    rgb_buffer: Vec<u8>,
    callback: Option<js_sys::Function>,
}

#[wasm_bindgen]
impl JpegStreamingStitcher {
    #[wasm_bindgen(constructor)]
    pub fn new(width: u32, height: u32, dpi: u32, quality: u8) -> JpegStreamingStitcher {
        JpegStreamingStitcher {
            width,
            height,
            dpi,
            quality: quality.min(100).max(1),
            active_tiles: Vec::new(),
            current_row: 0,
            rgb_buffer: Vec::new(),
            callback: None,
        }
    }

    pub fn start(&mut self, chunk_callback: js_sys::Function) -> Result<(), JsValue> {
        self.callback = Some(chunk_callback);
        // Pre-allocate RGB buffer for progressive filling
        // We'll fill it row by row as tiles come in
        Ok(())
    }

    /// Add tiles for a tile-row and process pixel rows
    /// For JPEG, we accumulate RGB data and encode at finish()
    pub fn add_and_process_tile_row(
        &mut self,
        tiles_info: Vec<u32>,
        pixel_data: Vec<u8>,
    ) -> Result<u32, JsValue> {
        let num_tiles = tiles_info.len() / 4;
        let mut offset = 0usize;
        let mut max_bottom = 0u32;

        for i in 0..num_tiles {
            let x = tiles_info[i * 4];
            let y = tiles_info[i * 4 + 1];
            let w = tiles_info[i * 4 + 2];
            let h = tiles_info[i * 4 + 3];

            let tile_size = (w as usize) * (h as usize) * 4;
            let tile_data = pixel_data[offset..offset + tile_size].to_vec();
            offset += tile_size;

            max_bottom = max_bottom.max(y + h);

            self.active_tiles.push(TileData {
                x, y, width: w, height: h, data: tile_data
            });
        }

        // Convert RGBA rows to RGB and store
        self.process_rows_until(max_bottom)?;
        self.active_tiles.retain(|t| !t.ends_before_row(self.current_row));

        Ok(self.current_row)
    }

    fn process_rows_until(&mut self, until_y: u32) -> Result<(), JsValue> {
        let target_row = until_y.min(self.height);

        if self.current_row >= target_row {
            return Ok(());
        }

        for y in self.current_row..target_row {
            for x in 0..self.width {
                let pixel = self.get_pixel(x, y);
                // JPEG is RGB, not RGBA - blend with white background if alpha < 255
                let alpha = pixel[3] as f32 / 255.0;
                let r = (pixel[0] as f32 * alpha + 255.0 * (1.0 - alpha)) as u8;
                let g = (pixel[1] as f32 * alpha + 255.0 * (1.0 - alpha)) as u8;
                let b = (pixel[2] as f32 * alpha + 255.0 * (1.0 - alpha)) as u8;
                self.rgb_buffer.push(r);
                self.rgb_buffer.push(g);
                self.rgb_buffer.push(b);
            }
        }

        self.current_row = target_row;
        Ok(())
    }

    fn get_pixel(&self, x: u32, y: u32) -> [u8; 4] {
        for tile in self.active_tiles.iter().rev() {
            if x >= tile.x && x < tile.x + tile.width && tile.covers_row(y) {
                let local_x = x - tile.x;
                let local_y = y - tile.y;
                return tile.get_pixel(local_x, local_y);
            }
        }
        [255, 255, 255, 255] // White background for JPEG
    }

    pub fn finish(&mut self, _chunk_callback: &js_sys::Function) -> Result<(), JsValue> {
        let callback = self.callback.take()
            .ok_or_else(|| JsValue::from_str("start() must be called first"))?;

        // Encode JPEG with DPI modification
        let mut jpeg_writer = JpegCallbackWriter::new(callback, self.dpi);

        let encoder = jpeg_encoder::Encoder::new(&mut jpeg_writer, self.quality);

        encoder.encode(
            &self.rgb_buffer,
            self.width as u16,
            self.height as u16,
            jpeg_encoder::ColorType::Rgb
        ).map_err(|e| JsValue::from_str(&format!("JPEG encode error: {}", e)))?;

        jpeg_writer.flush_all()?;

        // Clear the buffer
        self.rgb_buffer.clear();
        self.rgb_buffer.shrink_to_fit();

        Ok(())
    }

    pub fn memory_info(&self) -> String {
        let tiles_mem: usize = self.active_tiles.iter().map(|t| t.data.len()).sum();
        let rgb_mem = self.rgb_buffer.len();
        format!(
            "Active: {} tiles ({:.1} MB), RGB buffer: {:.1} MB, Row: {}/{}",
            self.active_tiles.len(),
            tiles_mem as f64 / 1024.0 / 1024.0,
            rgb_mem as f64 / 1024.0 / 1024.0,
            self.current_row,
            self.height
        )
    }

    pub fn current_row(&self) -> u32 {
        self.current_row
    }

    pub fn tile_count(&self) -> usize {
        self.active_tiles.len()
    }
}

// Alias for backward compatibility
#[wasm_bindgen]
pub struct TrueStreamingStitcher {
    inner: PngStreamingStitcher,
}

#[wasm_bindgen]
impl TrueStreamingStitcher {
    #[wasm_bindgen(constructor)]
    pub fn new(width: u32, height: u32, dpi: u32) -> TrueStreamingStitcher {
        TrueStreamingStitcher {
            inner: PngStreamingStitcher::new(width, height, dpi),
        }
    }

    pub fn start(&mut self, chunk_callback: js_sys::Function) -> Result<(), JsValue> {
        self.inner.start(chunk_callback)
    }

    pub fn add_and_process_tile_row(
        &mut self,
        tiles_info: Vec<u32>,
        pixel_data: Vec<u8>,
    ) -> Result<u32, JsValue> {
        self.inner.add_and_process_tile_row(tiles_info, pixel_data)
    }

    pub fn finish(&mut self, chunk_callback: &js_sys::Function) -> Result<(), JsValue> {
        self.inner.finish(chunk_callback)
    }

    pub fn memory_info(&self) -> String {
        self.inner.memory_info()
    }

    pub fn current_row(&self) -> u32 {
        self.inner.current_row()
    }

    pub fn tile_count(&self) -> usize {
        self.inner.tile_count()
    }
}

// Simple stitcher for smaller images (returns buffer instead of streaming)
#[wasm_bindgen]
pub struct ImageStitcher {
    width: u32,
    height: u32,
    dpi: u32,
    tiles: Vec<TileData>,
}

#[wasm_bindgen]
impl ImageStitcher {
    #[wasm_bindgen(constructor)]
    pub fn new(width: u32, height: u32, dpi: u32) -> ImageStitcher {
        ImageStitcher {
            width,
            height,
            dpi,
            tiles: Vec::new(),
        }
    }

    pub fn add_tile_data(&mut self, x: u32, y: u32, width: u32, height: u32, data: Vec<u8>) -> Result<(), JsValue> {
        let expected_len = (width as usize) * (height as usize) * 4;
        if data.len() != expected_len {
            return Err(JsValue::from_str(&format!(
                "Invalid data length: expected {} bytes, got {}",
                expected_len, data.len()
            )));
        }
        self.tiles.push(TileData { x, y, width, height, data });
        Ok(())
    }

    pub fn stitch(&self, format: OutputFormat, quality: u8) -> Result<Vec<u8>, JsValue> {
        match format {
            OutputFormat::Png => self.stitch_png(),
            OutputFormat::Jpeg => self.stitch_jpeg(quality),
        }
    }

    fn stitch_png(&self) -> Result<Vec<u8>, JsValue> {
        let mut buffer = Vec::new();

        let mut row_tiles: std::collections::HashMap<u32, Vec<&TileData>> = std::collections::HashMap::new();
        for tile in &self.tiles {
            for y in tile.y..(tile.y + tile.height).min(self.height) {
                row_tiles.entry(y).or_default().push(tile);
            }
        }

        {
            let mut encoder = png::Encoder::new(&mut buffer, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);

            let ppm = (self.dpi as f64 * 39.3701).round() as u32;
            encoder.set_pixel_dims(Some(png::PixelDimensions {
                xppu: ppm,
                yppu: ppm,
                unit: png::Unit::Meter,
            }));

            let mut writer = encoder.write_header()
                .map_err(|e| JsValue::from_str(&format!("PNG header error: {}", e)))?;

            let mut stream_writer = writer.stream_writer_with_size(self.width as usize * 4)
                .map_err(|e| JsValue::from_str(&format!("PNG stream error: {}", e)))?;

            let mut row_buffer = vec![0u8; (self.width as usize) * 4];
            let empty: Vec<&TileData> = Vec::new();

            for y in 0..self.height {
                let tiles = row_tiles.get(&y).unwrap_or(&empty);

                for x in 0..self.width {
                    let pixel = get_pixel_from_tiles(x, y, tiles);
                    let idx = (x as usize) * 4;
                    row_buffer[idx] = pixel[0];
                    row_buffer[idx + 1] = pixel[1];
                    row_buffer[idx + 2] = pixel[2];
                    row_buffer[idx + 3] = pixel[3];
                }

                stream_writer.write_all(&row_buffer)
                    .map_err(|e| JsValue::from_str(&format!("PNG write error: {}", e)))?;
            }

            stream_writer.finish()
                .map_err(|e| JsValue::from_str(&format!("PNG finish error: {}", e)))?;
        }

        Ok(buffer)
    }

    fn stitch_jpeg(&self, quality: u8) -> Result<Vec<u8>, JsValue> {
        let mut row_tiles: std::collections::HashMap<u32, Vec<&TileData>> = std::collections::HashMap::new();
        for tile in &self.tiles {
            for y in tile.y..(tile.y + tile.height).min(self.height) {
                row_tiles.entry(y).or_default().push(tile);
            }
        }

        // Build RGB buffer
        let mut rgb_buffer = Vec::with_capacity((self.width as usize) * (self.height as usize) * 3);
        let empty: Vec<&TileData> = Vec::new();

        for y in 0..self.height {
            let tiles = row_tiles.get(&y).unwrap_or(&empty);

            for x in 0..self.width {
                let pixel = get_pixel_from_tiles(x, y, tiles);
                // Blend with white background
                let alpha = pixel[3] as f32 / 255.0;
                let r = (pixel[0] as f32 * alpha + 255.0 * (1.0 - alpha)) as u8;
                let g = (pixel[1] as f32 * alpha + 255.0 * (1.0 - alpha)) as u8;
                let b = (pixel[2] as f32 * alpha + 255.0 * (1.0 - alpha)) as u8;
                rgb_buffer.push(r);
                rgb_buffer.push(g);
                rgb_buffer.push(b);
            }
        }

        let mut jpeg_buffer = Vec::new();
        let encoder = jpeg_encoder::Encoder::new(&mut jpeg_buffer, quality.min(100).max(1));

        encoder.encode(
            &rgb_buffer,
            self.width as u16,
            self.height as u16,
            jpeg_encoder::ColorType::Rgb
        ).map_err(|e| JsValue::from_str(&format!("JPEG encode error: {}", e)))?;

        // Modify JFIF APP0 to set DPI
        modify_jpeg_dpi(&mut jpeg_buffer, self.dpi);

        Ok(jpeg_buffer)
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    pub fn clear(&mut self) {
        self.tiles.clear();
    }
}

fn get_pixel_from_tiles(x: u32, y: u32, tiles: &[&TileData]) -> [u8; 4] {
    for tile in tiles.iter().rev() {
        if x >= tile.x && x < tile.x + tile.width {
            let local_x = x - tile.x;
            let local_y = y - tile.y;
            return tile.get_pixel(local_x, local_y);
        }
    }
    [0, 0, 0, 0]
}

/// Modify JFIF APP0 marker in JPEG buffer to set DPI
fn modify_jpeg_dpi(buffer: &mut [u8], dpi: u32) {
    if buffer.len() < 20 {
        return; // Buffer too small
    }

    // Check for JPEG SOI marker (0xFF 0xD8)
    if buffer[0] != 0xFF || buffer[1] != 0xD8 {
        return; // Not a JPEG
    }

    // Look for JFIF APP0 marker (0xFF 0xE0)
    if buffer.len() >= 4 && buffer[2] == 0xFF && buffer[3] == 0xE0 {
        // APP0 marker found
        let length = u16::from_be_bytes([buffer[4], buffer[5]]) as usize;

        if buffer.len() < 2 + 2 + length {
            return; // Not enough data
        }

        // Check if it's JFIF (should have "JFIF\0" at offset 6)
        if buffer.len() >= 11 && &buffer[6..11] == b"JFIF\0" && buffer.len() >= 20 {
            // Modify density unit and density values
            // Offset 13: density unit (1 = dots per inch, 2 = dots per cm)
            // Offset 14-15: X density (big endian u16)
            // Offset 16-17: Y density (big endian u16)
            buffer[13] = 1; // DPI unit
            let dpi_bytes = (dpi as u16).to_be_bytes();
            buffer[14] = dpi_bytes[0];
            buffer[15] = dpi_bytes[1];
            buffer[16] = dpi_bytes[0];
            buffer[17] = dpi_bytes[1];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_stitch_png() {
        let mut stitcher = ImageStitcher::new(100, 100, 72);

        let red_data = vec![255, 0, 0, 255].repeat(50 * 50);
        stitcher.add_tile_data(0, 0, 50, 50, red_data).unwrap();

        let result = stitcher.stitch(OutputFormat::Png, 100);
        assert!(result.is_ok());

        let png_data = result.unwrap();
        assert_eq!(&png_data[0..8], &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
    }

    #[test]
    fn test_simple_stitch_jpeg() {
        let mut stitcher = ImageStitcher::new(100, 100, 72);

        let red_data = vec![255, 0, 0, 255].repeat(50 * 50);
        stitcher.add_tile_data(0, 0, 50, 50, red_data).unwrap();

        let result = stitcher.stitch(OutputFormat::Jpeg, 90);
        assert!(result.is_ok());

        let jpeg_data = result.unwrap();
        // JPEG magic bytes
        assert_eq!(&jpeg_data[0..2], &[0xFF, 0xD8]);
    }
}
