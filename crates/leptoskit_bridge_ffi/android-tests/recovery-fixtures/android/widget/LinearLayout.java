package android.widget;
import android.content.Context;
import android.graphics.drawable.Drawable;
import android.view.ViewGroup;
public class LinearLayout extends ViewGroup {
    public LinearLayout(Context context) { super(context); }
    @Override protected void onLayout(boolean changed, int left, int top, int right, int bottom) {}
    @Override public void setBackground(Drawable value) {}
    @Override public void setBackgroundColor(int value) {}
    @Override public boolean isAttachedToWindow() { return false; }
}
