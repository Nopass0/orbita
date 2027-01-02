package dev.orbita.touch;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.MotionEvent;
import android.view.View;

/** One primary pointer. Leaving the canvas cancels the current stroke. */
public final class InkView extends View {
    private final Paint ink = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path stroke = new Path();
    private final float dp;
    private float x;
    private float y;
    private int width;
    private int height;
    private int segments;
    private boolean active;

    public InkView(Context context) {
        super(context);
        dp = context.getResources().getDisplayMetrics().density;
        ink.setStrokeCap(Paint.Cap.ROUND);
        ink.setStrokeJoin(Paint.Join.ROUND);
        setBackgroundColor(0xff1b304e);
    }

    @Override protected void onSizeChanged(int w, int h, int oldW, int oldH) {
        super.onSizeChanged(w, h, oldW, oldH);
        width = w;
        height = h;
        x = oldW == 0 ? w * 0.5f : x * w / oldW;
        y = oldH == 0 ? h * 0.5f : y * h / oldH;
        stroke.reset();
        segments = 0;
        active = false;
    }

    public void clear() {
        x = width * 0.5f;
        y = height * 0.5f;
        stroke.reset();
        segments = 0;
        active = false;
        postInvalidate();
    }

    @Override public boolean onTouchEvent(MotionEvent event) {
        if (event.getPointerCount() != 1 || event.getPointerId(event.getActionIndex()) != 0) {
            return super.onTouchEvent(event);
        }
        int action = event.getActionMasked();
        if (action == MotionEvent.ACTION_DOWN) {
            x = event.getX();
            y = event.getY();
            stroke.reset();
            stroke.moveTo(x, y);
            active = true;
            segments = 0;
            invalidate();
        } else if (action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_UP) {
            if (segments == 120) {
                stroke.reset();
                stroke.moveTo(x, y);
                segments = 0;
            }
            x = event.getX(0);
            y = event.getY(0);
            stroke.lineTo(x, y);
            segments++;
            if (event.getAction() == MotionEvent.ACTION_UP) {
                active = false;
                postInvalidate();
                postInvalidateOnAnimation();
            } else {
                invalidate();
            }
        } else if (action == MotionEvent.ACTION_CANCEL) {
            x = width * 0.5f;
            y = height * 0.5f;
            stroke.reset();
            segments = 0;
            active = false;
            invalidate();
        } else {
            return super.onTouchEvent(event);
        }
        return true;
    }

    @Override protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        ink.setStyle(Paint.Style.STROKE);
        ink.setStrokeWidth(dp);
        ink.setColor(0xff2a4364);
        float inset = 14f * dp;
        for (int i = 1; i < 4; i++) {
            float u = width * i * 0.25f;
            float v = height * i * 0.25f;
            canvas.drawLine(u, inset, u, height - inset, ink);
            canvas.drawLine(inset, v, width - inset, v, ink);
        }
        if (segments > 0) {
            ink.setColor(0xff91a6ff);
            ink.setStrokeWidth(5f * dp);
            canvas.drawPath(stroke, ink);
        }
        ink.setStyle(Paint.Style.FILL);
        ink.setColor(active ? 0x5545e5c0 : 0x55ffcb78);
        canvas.drawCircle(x, y, 17f * dp, ink);
        ink.setColor(active ? 0xff45e5c0 : 0xffffcb78);
        canvas.drawCircle(x, y, 8f * dp, ink);
    }
}
