import { afterEach, beforeEach, describe, it, mock } from "node:test";
import { expect } from "expect";
import { fn, spyOn } from "jest-mock";
import webpack from "webpack";
import Server from "../../lib/Server.js";
import config from "../fixtures/simple-config/webpack.config.js";
import portsMap from "../ports-map.js";

const port = portsMap["open-option"];

describe('"open" option', () => {
  let compiler;
  let open;
  let openMock;

  beforeEach(async () => {
    compiler = webpack(config);

    openMock = mock.module("open", {
      defaultExport: fn(() => Promise.resolve()),
    });

    open = (await import("open")).default;
  });

  afterEach(() => {
    open.mockClear();
    openMock.restore();
  });


  it("should log warning when can't open", async () => {
    open.mockRejectedValue(undefined);

    const loggerWarnSpy = fn();
    const getInfrastructureLoggerSpy = spyOn(
      compiler,
      "getInfrastructureLogger",
    ).mockImplementation(() => ({
      warn: loggerWarnSpy,
      info: () => {},
      log: () => {},
    }));

    const server = new Server(
      {
        port,
        open: true,
      },
      compiler,
    );

    await server.start();
    await server.stop();

    expect(open).toHaveBeenCalledWith(`http://localhost:${port}/`, {
      wait: false,
    });
    expect(loggerWarnSpy).toHaveBeenCalledWith(
      `Unable to open "http://localhost:${port}/" page. If you are running in a headless environment, please do not use the "open" option or related flags like "--open", "--open-target", and "--open-app-name".`,
    );

    getInfrastructureLoggerSpy.mockRestore();
    loggerWarnSpy.mockRestore();
  });
});
