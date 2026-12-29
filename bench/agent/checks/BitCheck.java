import org.apache.lucene.util.BitUtil;
import java.util.Random;

public class BitCheck {
  static void require(boolean b) { if (!b) throw new AssertionError(); }
  static void reject(Runnable op) {
    try { op.run(); throw new AssertionError(); }
    catch (IllegalArgumentException ok) {}
  }
  public static void main(String[] args) {
    Random rng = new Random(4242);
    for (int n = 0; n <= 32; ++n) {
      long mask = (1L << n) - 1;
      for (int i = 0; i < 500; ++i) {
        int a = rng.nextInt(), b = rng.nextInt();
        long x = 0, flipped = 0;
        for (int k = 0; k < n; ++k) {
          long lo = (a >>> k) & 1, hi = (b >>> k) & 1;
          x |= (lo | hi << 1) << (2*k);
          flipped |= (hi | lo << 1) << (2*k);
        }
        require(BitUtil.interleave(a,b,n) == x);
        long noisy = n == 32 ? x : x | (-1L << (2*n));
        require(BitUtil.deinterleave(noisy,n,false) == (int)(a & mask));
        require(BitUtil.deinterleave(noisy,n,true) == (int)(b & mask));
        require(BitUtil.flipFlop(noisy,n) == flipped);
        if (n == 32) require(BitUtil.interleave(a,b) == x && BitUtil.flipFlop(x) == flipped);
      }
    }
    for (int n : new int[]{-1,33,Integer.MIN_VALUE,Integer.MAX_VALUE}) {
      reject(() -> BitUtil.interleave(0,0,n));
      reject(() -> BitUtil.deinterleave(0,n,true));
      reject(() -> BitUtil.flipFlop(0,n));
    }
  }
}
