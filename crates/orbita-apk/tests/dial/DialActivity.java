package dev.orbita.dial;

import android.app.Activity;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Typeface;
import android.os.Bundle;
import android.view.View;
import android.widget.ImageView;
import android.widget.TextView;

/** A single bitmap is shared between a circular gauge and a progress bar. */
public final class DialActivity extends Activity implements View.OnClickListener {
    private Bitmap bitmap;
    private Canvas canvas;
    private RectF ring;
    private Paint ink;
    private TextView value;
    private boolean advanced;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        bitmap = Bitmap.createBitmap(320, 184, Bitmap.Config.ARGB_8888);
        canvas = new Canvas(bitmap);
        ink = new Paint(Paint.ANTI_ALIAS_FLAG);
        ring = new RectF(21, 27, 151, 157);
        ring.inset(7, 7);
        ImageView dial = findViewById(R.id.dial);
        dial.setImageBitmap(bitmap);
        value = findViewById(R.id.value);
        findViewById(R.id.update).setOnClickListener(this);
        render();
    }

    @Override public void onClick(View view) {
        advanced = !advanced;
        render();
    }

    private void render() {
        String label = advanced ? "Goal 75%" : "Goal 25%";
        ink.setColor(0xff10233a);
        canvas.drawPaint(ink);
        ink.setStyle(Paint.Style.STROKE);
        ink.setStrokeWidth(14);
        ink.setStrokeCap(Paint.Cap.ROUND);
        ink.setColor(0xff2e4961);
        canvas.drawOval(ring, ink);
        ink.setColor(0xff5aedc6);
        canvas.drawArc(ring, 0, advanced ? 270 : 90, false, ink);
        ink.setStyle(Paint.Style.FILL);
        ink.setColor(0xffeff9ff);
        ink.setTextSize(28);
        ink.setTypeface(Typeface.DEFAULT_BOLD);
        ink.setTextAlign(Paint.Align.CENTER);
        canvas.drawText(label, 5, 8, ring.centerX(), 102, ink);
        ink.setTextAlign(Paint.Align.LEFT);
        ink.setTextSize(17);
        canvas.drawText("Daily target", 176, 78, ink);
        ink.setColor(0xff2e4961);
        canvas.drawRoundRect(176, 94, 296, 108, 7, 7, ink);
        ink.setColor(0xff5aedc6);
        RectF bar = new RectF();
        bar.set(176, 94, advanced ? 266 : 206, 108);
        canvas.drawRoundRect(bar, 7, 7, ink);
        if (!ring.contains(86, 92) || bar.isEmpty() || bitmap.getPixel(127, 133) != 0xff5aedc6
                || bitmap.getPixel(210, 100) != (advanced ? 0xff5aedc6 : 0xff2e4961)) {
            value.setText("Pixel mismatch");
        } else {
            value.setText(label);
        }
    }
}
