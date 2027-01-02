package dev.orbita.plot;

import android.app.Activity;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.Typeface;
import android.os.Bundle;
import android.view.View;
import android.widget.ImageView;
import android.widget.TextView;

/** All visible samples come from this APK. No sensors or permissions. */
public final class PlotActivity extends Activity implements View.OnClickListener {
    private Bitmap bitmap;
    private Canvas canvas;
    private Paint ink;
    private Path line;
    private TextView value;
    private boolean bright;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        bitmap = Bitmap.createBitmap(320, 184, Bitmap.Config.ARGB_8888);
        canvas = new Canvas(bitmap);
        ink = new Paint(Paint.ANTI_ALIAS_FLAG);
        line = new Path();
        value = findViewById(R.id.value);
        ImageView plot = findViewById(R.id.plot);
        plot.setImageBitmap(bitmap);
        findViewById(R.id.update).setOnClickListener(this);
        render();
    }

    @Override public void onClick(View view) {
        bright = !bright;
        render();
    }

    private void render() {
        bitmap.eraseColor(Color.rgb(18, 39, 60));
        ink.setStyle(Paint.Style.FILL);
        ink.setColor(Color.rgb(239, 249, 255));
        ink.setTypeface(Typeface.DEFAULT_BOLD);
        ink.setTextAlign(Paint.Align.LEFT);
        ink.setTextSize(22);
        canvas.drawText(bright ? "420 lx" : "240 lx", 20, 32, ink);

        ink.setStrokeCap(Paint.Cap.ROUND);
        ink.setStrokeWidth(1);
        ink.setColor(Color.argb(46, 215, 241, 252));
        canvas.drawLine(20, 54, 300, 54, ink);
        canvas.drawLine(20, 96, 300, 96, ink);
        canvas.drawLine(20, 138, 300, 138, ink);

        line.reset();
        line.moveTo(20, 126);
        line.lineTo(70, 115);
        line.lineTo(118, 71);
        line.lineTo(163, 96);
        line.lineTo(208, 77);
        line.lineTo(252, 91);
        line.lineTo(300, bright ? 44 : 81);
        Path area = new Path(line);
        area.lineTo(300, 138);
        area.lineTo(20, 138);
        area.close();
        int accent = bright ? Color.rgb(249, 203, 99) : Color.rgb(104, 232, 199);
        ink.setColor(accent);
        ink.setAlpha(46);
        canvas.drawPath(area, ink);
        ink.setColor(accent);
        ink.setStyle(Paint.Style.STROKE);
        ink.setStrokeWidth(3);
        canvas.drawPath(line, ink);
        ink.setStyle(Paint.Style.FILL);
        canvas.drawCircle(300, bright ? 44 : 81, 7, ink);
        ink.setColor(Color.WHITE);
        canvas.drawCircle(300, bright ? 44 : 81, 3, ink);
        ink.setTypeface(Typeface.DEFAULT);
        ink.setTextSize(13);
        canvas.drawText("09:00", 20, 164, ink);
        ink.setTextAlign(Paint.Align.CENTER);
        canvas.drawText("12:00", 160, 164, ink);
        ink.setTextAlign(Paint.Align.RIGHT);
        canvas.drawText("15:00", 300, 164, ink);
        ink.setColor(accent);
        canvas.drawRect(277, 21, 297, 26, ink);
        if (bitmap.getPixel(285, 23) != accent || bitmap.getWidth() != canvas.getWidth()
                || bitmap.getHeight() != canvas.getHeight()) {
            value.setText("Pixel mismatch");
        } else {
            value.setText(bright ? "Bright · 420 lx" : "Soft · 240 lx");
        }
    }
}
