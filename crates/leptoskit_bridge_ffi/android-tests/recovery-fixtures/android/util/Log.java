package android.util;
import java.io.PrintWriter;
import java.io.StringWriter;
public final class Log {
    public static final int INFO = 4;
    public static final int WARN = 5;
    public static final int ERROR = 6;
    public static int println(int priority, String tag, String message) {
        System.err.println(tag + ": " + message);
        return 0;
    }

    public static String getStackTraceString(Throwable error) {
        StringWriter out = new StringWriter();
        error.printStackTrace(new PrintWriter(out));
        return out.toString();
    }
}
