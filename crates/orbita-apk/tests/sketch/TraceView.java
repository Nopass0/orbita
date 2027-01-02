package dev.orbita.sketch;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;
import java.util.Locale;

/** A drawable View using only standard Android APIs. */
public final class TraceView extends View {
    private static final int LIMIT = 120;
    private final float[] values = new float[LIMIT];
    private final Paint ink = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint tint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path trace = new Path();
    private final float unit;
    private int start;
    private int count;

    public TraceView(Context context) {
        super(context);
        unit = context.getResources().getDisplayMetrics().density;
        setBackgroundColor(Color.rgb(19, 38, 59));
        ink.setStyle(Paint.Style.STROKE);
        ink.setStrokeWidth(2.5f * unit);
        ink.setColor(0xff65e0c7);
        tint.setStyle(Paint.Style.FILL);
        tint.setTextSize(15f * unit);
    }

    public void clear() {
        count = 0;
        start = 0;
        invalidate();
    }

    public void add(float value) {
        values[(start + count) % LIMIT] = value;
        if (count < LIMIT) {
            count++;
        } else {
            start = (start + 1) % LIMIT;
        }
        invalidate();
    }

    @Override protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        float left = unit * 14f;
        float right = getWidth() - left;
        float base = getHeight() - unit * 16f;
        float scale = (base - unit * 32f) / 100f;
        tint.setColor(0xff324c62);
        for (int n = 0; n <= 100; n += 25) {
            float row = base - scale * n;
            canvas.drawLine(left, row, right, row, tint);
        }
        tint.setColor(0xffeff6fc);
        if (count == 0) {
            canvas.drawText("No samples", left, unit * 21f, tint);
            return;
        }
        float last = values[(start + count - 1) % LIMIT];
        canvas.drawText(String.format(Locale.US, "%.0f", last), left, unit * 21f, tint);
        float step = (right - left) / Math.max(1f, count - 1f);
        trace.reset();
        trace.moveTo(left, base - values[start] * scale);
        for (int i = 1; i < count; i++) {
            trace.lineTo(left + i * step, base - values[(start + i) % LIMIT] * scale);
        }
        Path area = new Path(trace);
        float x = left + (count - 1) * step;
        area.lineTo(x, base);
        area.lineTo(left, base);
        area.close();
        tint.setColor(Color.argb(72, 94, 224, 199));
        if (count > 1) {
            canvas.drawPath(area, tint);
            canvas.drawPath(trace, ink);
        }
        tint.setColor(0xffeff6fc);
        canvas.drawCircle(x, base - last * scale, 3.5f * unit, tint);
    }
}
