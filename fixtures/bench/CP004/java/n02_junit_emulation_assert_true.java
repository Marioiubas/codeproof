package org.junit;

import java.util.Collections;
import org.junit.runner.RunWith;
import org.junit.runners.JUnit4;

@RunWith(JUnit4.class)
@SuppressWarnings({"SelfAssertion", "TestExceptionChecker"})
public class AssertTest {

  private final Object obj1 = Collections.nCopies(1, "data");
  private final Object obj2 = Collections.nCopies(2, "data");
  private final Object obj1Equal = Collections.nCopies(1, "data");

  @Test
  public void testAssertTrue() {
    Assert.assertTrue(true);
    Assert.assertTrue("should_never_be_in_the_log", true);
  }

  @Test(expected = AssertionError.class)
  public void testAssertTrueFail() {
    Assert.assertTrue(false);
  }

  @Test(expected = AssertionError.class)
  public void testAssertTrueFailWithMessage() {
    Assert.assertTrue("msg", false);
  }

}
