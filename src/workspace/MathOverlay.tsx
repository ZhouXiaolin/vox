import { Image, View } from "nsh";
import { mathPreviews, setPreviewImageSize } from "../state/mathPreview";

const PNG_SCALE = 2;

export function MathOverlay(props: { pane: number; background: string }) {
  const preview = mathPreviews()[props.pane];
  const blocks = preview ? preview.blocks.filter((b) => b.uri != null) : [];
  if (!preview || blocks.length === 0) return null;
  const { padX, padY, cellH, cols, cellW } = preview;
  const boxW = Math.max(0, cols * cellW);
  return (
    <View testID="math-overlay" class="absolute inset-0" style={{ pointerEvents: "none", overflow: "hidden" }}>
      <Each of={blocks} key={(b) => b.key}>
        {(b) => {
          const block = b();
          const top = padY + block.rowStart * cellH;
          const height = (block.rowEnd - block.rowStart + 1) * cellH;
          const natW = block.width ? block.width / PNG_SCALE : 0;
          const natH = block.height ? block.height / PNG_SCALE : 0;
          const scale = natW > 0 && natH > 0 ? Math.min(1, boxW / natW, height / natH) : 0;
          const style = scale > 0 ? { width: natW * scale, height: natH * scale } : { width: boxW, height, objectFit: "contain" as const };
          return (
            <View class="absolute overflow-hidden" style={{ left: padX, top, width: boxW, height, backgroundColor: props.background }}>
              <View class="flex-1 items-center justify-center">
                <Image
                  src={block.uri}
                  onLoad={(e) => setPreviewImageSize(props.pane, block.key, e.size.width, e.size.height)}
                  style={style}
                />
              </View>
            </View>
          );
        }}
      </Each>
    </View>
  );
}