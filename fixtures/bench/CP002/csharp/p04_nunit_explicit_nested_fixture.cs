namespace NUnit.Framework.Tests.Attributes
{
    [NonParallelizable]
    public class TimeoutTests : ThreadingTests
    {
        [Explicit("Tests that demonstrate Timeout failure")]
        public class ExplicitTests
        {
            [Test, Timeout(50)]
            public void TestTimesOut()
            {
                while (true)
                    ;
            }

            [Test, Timeout(50), RequiresThread]
            public void TestTimesOutUsingRequiresThread()
            {
                while (true)
                    ;
            }

            [Test, Timeout(50), Apartment(ApartmentState.STA)]
            public void TestTimesOutInSTA()
            {
                while (true)
                    ;
            }
        }
    }
}
