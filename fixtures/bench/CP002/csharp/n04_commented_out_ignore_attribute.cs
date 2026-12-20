namespace Newtonsoft.Json.Tests
{
    [TestFixture]
    public class JsonConvertTest : TestFixtureBase
    {
        //[Test]
        //[Ignore("https://github.com/dotnet/roslyn/issues/36974")]
        //public void JsonConverterConstructor_OverloadsWithBaseTypes()
        //{
        //    OverloadWithBaseType value = new OverloadWithBaseType();
        //    string json = JsonConvert.SerializeObject(value);

        //    Assert.AreEqual("{\"Overload\":\"IList<string>\"}", json);
        //}


        [Test]
        public void CustomDoubleRounding()
        {
            var measurements = new Measurements
            {
                Loads = new List<double> { 23283.567554707258, 23224.849899771067, 23062.5, 22846.272519910868, 22594.281246368635 },
                Positions = new List<double> { 57.724227689317019, 60.440934405753069, 63.444192925248643, 66.813119113482557, 70.4496501404433 },
                Gain = 12345.67895111213
            };

            string json = JsonConvert.SerializeObject(measurements);

            Assert.AreEqual("{\"Positions\":[57.72,60.44,63.44,66.81,70.45],\"Loads\":[23284.0,23225.0,23062.0,22846.0,22594.0],\"Gain\":12345.679}", json);
        }
    }
}
