using System;
using System.IO;
using System.Security.AccessControl;
using Serilog.Core;
using Serilog.Debugging;
using Serilog.Events;
using Serilog.Formatting;

namespace Serilog.Sinks.File;

public sealed partial class SharedFileSink : IFileSink
{
    bool IFileSink.EmitOrOverflow(LogEvent logEvent)
    {
        if (logEvent == null) throw new ArgumentNullException(nameof(logEvent));

        lock (_syncRoot)
        {
            try
            {
                _textFormatter.Format(logEvent, _output);
                _output.Flush();
                var bytes = _writeBuffer.GetBuffer();
                var length = (int) _writeBuffer.Length;
                if (length > _fileStreamBufferLength)
                {
                    var oldOutput = _fileOutput;

                    _fileOutput = new FileStream(
                        _path,
                        FileMode.Append,
                        FileSystemRights.AppendData,
                        FileShare.ReadWrite,
                        length,
                        FileOptions.None);
                    _fileStreamBufferLength = length;

                    oldOutput.Dispose();
                }

                if (_fileSizeLimitBytes != null)
                {
                    try
                    {
                        if (_fileOutput.Length >= _fileSizeLimitBytes.Value)
                            return false;
                    }
                    catch (FileNotFoundException) { } // Cheaper and more reliable than checking existence
                }

                _fileOutput.Write(bytes, 0, length);
                _fileOutput.Flush();
                return true;
            }
            catch
            {
                // Make sure there's no leftover cruft in there.
                _output.Flush();
                throw;
            }
            finally
            {
                _writeBuffer.Position = 0;
                _writeBuffer.SetLength(0);
            }
        }
    }
}
