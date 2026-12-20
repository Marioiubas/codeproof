package com.google.errorprone.bugpatterns;

import static com.google.errorprone.BugCheckerRefactoringTestHelper.FixChoosers.FIRST;

import com.google.errorprone.BugCheckerRefactoringTestHelper;
import com.google.errorprone.BugCheckerRefactoringTestHelper.FixChoosers;
import com.google.errorprone.CompilationTestHelper;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.junit.runners.JUnit4;

/// Unit tests for the missing fail matcher.
@RunWith(JUnit4.class)
public class MissingFailTest {

  private final CompilationTestHelper compilationHelper =
      CompilationTestHelper.newInstance(MissingFail.class, getClass());
  private final BugCheckerRefactoringTestHelper refactoringHelper =
      BugCheckerRefactoringTestHelper.newInstance(MissingFail.class, getClass());

  @Test
  public void positiveCases() {
    compilationHelper
        .addSourceLines(
            "MissingFailPositiveCases.java",
            """
            package com.google.errorprone.bugpatterns.testdata;

            import junit.framework.TestCase;
            import org.junit.Assert;
            import org.mockito.Mockito;

            /** Test cases for missing fail */
            public class MissingFailPositiveCases extends TestCase {

              private boolean foo = true;

              public void expectedException_emptyCatch() {
                try {
                  // BUG: Diagnostic contains: fail()
                  dummyMethod();
                } catch (Exception expected) {
                }
              }

              public void catchAssert() {
                try {
                  // BUG: Diagnostic contains: fail()
                  dummyMethod();
                } catch (Exception e) {
                  assertDummy();
                }
              }

              public void catchVerify() {
                try {
                  // BUG: Diagnostic contains: fail()
                  dummyMethod();
                } catch (Exception e) {
                  verifyDummy();
                }
              }

              public void expectedException_throwOutsideTryTree() throws Exception {
                try {
                  // BUG: Diagnostic contains: fail()
                  dummyMethod();
                } catch (Exception expected) {
                }
                throw new Exception();
              }

              public void expectedException_assertLastCall() throws Exception {
                try {
                  dummyMethod();
                  // BUG: Diagnostic contains: fail()
                  assertDummy();
                } catch (Exception expected) {
                }
                throw new Exception();
              }

              public void expectedException_fieldAssignmentInCatch() {
                try {
                  // BUG: Diagnostic contains: fail()
                  dummyMethod();
                } catch (Exception expected) {
                  foo = true;
                }
              }

              public void catchAssert_noopAssertLastCall() {
                try {
                  dummyMethod();
                  // BUG: Diagnostic contains: fail()
                  Assert.assertTrue(true);
                } catch (Exception e) {
                  assertDummy();
                }
              }

              private static void dummyMethod() {}

              private static void assertDummy() {}

              private static void verifyDummy() {}
            }
            """)
        .doTest();
  }
}
