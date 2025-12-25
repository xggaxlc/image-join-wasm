/**
 * High-level TypeScript wrapper for the image-join-wasm library
 */

import init, {
    ImageStitcher as WasmImageStitcher,
    RowStitcher as WasmRowStitcher,
    StreamingStitcher as WasmStreamingStitcher,
    OutputFormat,
    init_panic_hook,
} from './pkg/image_join_wasm.js';

export { OutputFormat };

export interface TileData {
    /** X position in the final image (pixels) */
    x: number;
    /** Y position in the final image (pixels) */
    y: number;
    /** Width of the tile (pixels) */
    width: number;
    /** Height of the tile (pixels) */
    height: number;
    /** RGBA pixel data (Uint8Array or Uint8ClampedArray) */
    data: Uint8Array | Uint8ClampedArray;
}

export interface StitchOptions {
    /** Output format (PNG or JPEG) - currently only PNG is supported */
    format: 'png' | 'jpeg';
    /** DPI for the output image (default: 72) */
    dpi?: number;
    /** JPEG quality 1-100 (default: 90, ignored for PNG) */
    quality?: number;
}

let initialized = false;

/**
 * Initialize the WASM module. Must be called before using any other functions.
 */
export async function initialize(): Promise<void> {
    if (initialized) return;
    await init();
    init_panic_hook();
    initialized = true;
}

/**
 * Stitch multiple tiles into a single large image.
 * For smaller images that fit in memory.
 *
 * @param width - Total width of the output image
 * @param height - Total height of the output image
 * @param tiles - Array of tiles to stitch together
 * @param options - Output options (format, DPI, quality)
 * @returns Uint8Array containing the encoded image data
 *
 * @example
 * ```typescript
 * await initialize();
 *
 * // Get tile data from canvas elements
 * const tiles: TileData[] = canvases.map((canvas, i) => {
 *     const ctx = canvas.getContext('2d')!;
 *     const imageData = ctx.getImageData(0, 0, canvas.width, canvas.height);
 *     return {
 *         x: (i % cols) * tileWidth,
 *         y: Math.floor(i / cols) * tileHeight,
 *         width: canvas.width,
 *         height: canvas.height,
 *         data: imageData.data,
 *     };
 * });
 *
 * const imageData = await stitchImage(20000, 10000, tiles, {
 *     format: 'png',
 *     dpi: 300,
 * });
 *
 * // Create download link
 * const blob = new Blob([imageData], { type: 'image/png' });
 * const url = URL.createObjectURL(blob);
 * ```
 */
export async function stitchImage(
    width: number,
    height: number,
    tiles: TileData[],
    options: StitchOptions
): Promise<Uint8Array> {
    if (!initialized) {
        await initialize();
    }

    const format = options.format === 'png' ? OutputFormat.Png : OutputFormat.Jpeg;
    const dpi = options.dpi ?? 72;
    const quality = options.quality ?? 90;

    const stitcher = new WasmImageStitcher(width, height, dpi);

    try {
        for (const tile of tiles) {
            const data = tile.data instanceof Uint8ClampedArray
                ? new Uint8Array(tile.data.buffer, tile.data.byteOffset, tile.data.byteLength)
                : tile.data;
            stitcher.add_tile_data(tile.x, tile.y, tile.width, tile.height, data);
        }

        return stitcher.stitch(format, quality);
    } finally {
        stitcher.free();
    }
}

/**
 * Stream stitch tiles directly to a file using File System Access API.
 * Use this for very large images that don't fit in memory.
 *
 * @param width - Total width of the output image
 * @param height - Total height of the output image
 * @param tiles - Array of tiles to stitch together
 * @param writableStream - WritableStream from File System Access API
 * @param options - Output options (DPI)
 * @returns Number of bytes written
 *
 * @example
 * ```typescript
 * await initialize();
 *
 * const fileHandle = await window.showSaveFilePicker({
 *     suggestedName: 'output.png',
 *     types: [{ description: 'PNG', accept: { 'image/png': ['.png'] } }]
 * });
 * const writableStream = await fileHandle.createWritable();
 *
 * await stitchToStream(20000, 10000, tiles, writableStream, { dpi: 300 });
 *
 * await writableStream.close();
 * ```
 */
export async function stitchToStream(
    width: number,
    height: number,
    tiles: TileData[],
    writableStream: FileSystemWritableFileStream,
    options: { dpi?: number }
): Promise<number> {
    if (!initialized) {
        await initialize();
    }

    const dpi = options.dpi ?? 72;
    const stitcher = new WasmRowStitcher(width, height, dpi);

    try {
        // Add all tiles
        for (const tile of tiles) {
            const data = tile.data instanceof Uint8ClampedArray
                ? new Uint8Array(tile.data.buffer, tile.data.byteOffset, tile.data.byteLength)
                : tile.data;
            stitcher.add_tile(tile.x, tile.y, tile.width, tile.height, data);
        }

        // Stream to file
        let bytesWritten = 0;
        const writeChunk = (chunk: Uint8Array) => {
            writableStream.write(chunk);
            bytesWritten += chunk.length;
        };

        stitcher.finish_to_stream(writeChunk);
        return bytesWritten;
    } finally {
        stitcher.free();
    }
}

/**
 * Incrementally stitch tiles row by row and stream to file.
 * This is the most memory-efficient approach for very large images.
 *
 * @example
 * ```typescript
 * await initialize();
 *
 * const fileHandle = await window.showSaveFilePicker({...});
 * const writableStream = await fileHandle.createWritable();
 *
 * const stitcher = new IncrementalStitcher(40000, 20000, 300);
 *
 * // Process tile rows one at a time
 * for (let row = 0; row < tileRows; row++) {
 *     const tilesForRow = generateTilesForRow(row);
 *     stitcher.addTileRow(tilesForRow);
 * }
 *
 * await stitcher.finishToStream(writableStream);
 * await writableStream.close();
 * ```
 */
export class IncrementalStitcher {
    private stitcher: WasmStreamingStitcher;
    private started = false;

    constructor(width: number, height: number, dpi = 72) {
        this.stitcher = new WasmStreamingStitcher(width, height, dpi);
    }

    /**
     * Add a row of tiles. Tiles must be added top-to-bottom.
     */
    addTileRow(tiles: TileData[]): void {
        const tilesInfo = new Uint32Array(tiles.length * 4);
        let totalDataSize = 0;

        for (let i = 0; i < tiles.length; i++) {
            const tile = tiles[i];
            tilesInfo[i * 4] = tile.x;
            tilesInfo[i * 4 + 1] = tile.y;
            tilesInfo[i * 4 + 2] = tile.width;
            tilesInfo[i * 4 + 3] = tile.height;
            totalDataSize += tile.width * tile.height * 4;
        }

        const pixelData = new Uint8Array(totalDataSize);
        let offset = 0;

        for (const tile of tiles) {
            const data = tile.data instanceof Uint8ClampedArray
                ? new Uint8Array(tile.data.buffer, tile.data.byteOffset, tile.data.byteLength)
                : tile.data;
            pixelData.set(data, offset);
            offset += data.length;
        }

        this.stitcher.add_tile_row(tilesInfo, pixelData);
    }

    /**
     * Finish processing and stream to file.
     */
    async finishToStream(writableStream: FileSystemWritableFileStream): Promise<number> {
        let bytesWritten = 0;
        const writeChunk = (chunk: Uint8Array) => {
            writableStream.write(chunk);
            bytesWritten += chunk.length;
        };

        this.stitcher.start(writeChunk);
        this.stitcher.finish_to_stream();
        return bytesWritten;
    }

    /**
     * Get memory usage info
     */
    memoryInfo(): string {
        return this.stitcher.memory_info();
    }

    /**
     * Free WASM resources
     */
    free(): void {
        this.stitcher.free();
    }
}

/**
 * Helper to convert a canvas element to TileData
 */
export function canvasToTile(
    canvas: HTMLCanvasElement,
    x: number,
    y: number
): TileData {
    const ctx = canvas.getContext('2d');
    if (!ctx) {
        throw new Error('Could not get 2D context from canvas');
    }

    const imageData = ctx.getImageData(0, 0, canvas.width, canvas.height);

    return {
        x,
        y,
        width: canvas.width,
        height: canvas.height,
        data: imageData.data,
    };
}

/**
 * Helper to create a downloadable blob from the stitched image data
 */
export function createImageBlob(data: Uint8Array, format: 'png' | 'jpeg'): Blob {
    const mimeType = format === 'png' ? 'image/png' : 'image/jpeg';
    return new Blob([data], { type: mimeType });
}

/**
 * Helper to trigger a download of the stitched image
 */
export function downloadImage(
    data: Uint8Array,
    filename: string,
    format: 'png' | 'jpeg'
): void {
    const blob = createImageBlob(data, format);
    const url = URL.createObjectURL(blob);

    const link = document.createElement('a');
    link.href = url;
    link.download = filename;
    document.body.appendChild(link);
    link.click();
    document.body.removeChild(link);

    URL.revokeObjectURL(url);
}
