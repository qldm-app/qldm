// Starts yt-dlp. Android only runs programs from the folder for the libraries of the app, so this program, the
// library of Python and its modules (libpy_*.so) are in that folder. The Python files are assets of the app, which
// Python reads from the package (base.apk), two folders above.
#include <Python.h>
#include <libgen.h>
#include <unistd.h>

static const char MODULES[] =
    "import sys, posix\n"
    "from importlib.machinery import ExtensionFileLoader\n"
    "from importlib.util import spec_from_file_location\n"
    "class Modules:\n"
    "    @staticmethod\n"
    "    def find_spec(name, path=None, target=None):\n"
    "        file = f'{sys.platlibdir}/libpy_{name}.so'\n"
    "        try:\n"
    "            posix.stat(file)\n"
    "        except OSError:\n"
    "            return None\n"
    "        return spec_from_file_location(name, file, loader=ExtensionFileLoader(name, file))\n"
    "sys.meta_path.append(Modules)\n";

static const char START[] = "import yt_dlp\nyt_dlp.main()\n";

// The module that decompresses the Python files must be there before the first of them is read.
PyObject *PyInit_zlib(void);

static void check(PyStatus status) {
  if (PyStatus_Exception(status)) Py_ExitStatusException(status);
}

int main(int count, char **args) {
  char program[4096];
  ssize_t length = readlink("/proc/self/exe", program, sizeof program - 1);
  if (length < 0) return 1;
  program[length] = 0;
  const char *folder = dirname(program);
  char files[4200];
  snprintf(files, sizeof files, "%s/../../base.apk/assets/python", folder);

  PyImport_AppendInittab("zlib", PyInit_zlib);

  PyPreConfig before;
  PyPreConfig_InitIsolatedConfig(&before);
  before.utf8_mode = 1;
  check(Py_PreInitialize(&before));

  PyConfig config;
  PyConfig_InitIsolatedConfig(&config);
  config.site_import = 0;
  config.write_bytecode = 0;
  check(PyConfig_SetBytesArgv(&config, count, args));
  check(PyConfig_SetBytesString(&config, &config.platlibdir, folder));
  check(PyConfig_SetBytesString(&config, &config.home, folder));
  wchar_t *path = Py_DecodeLocale(files, NULL);
  config.module_search_paths_set = 1;
  check(PyWideStringList_Append(&config.module_search_paths, path));
  check(Py_InitializeFromConfig(&config));
  if (PyRun_SimpleString(MODULES) != 0) return 1;
  return PyRun_SimpleString(START) == 0 ? 0 : 1;
}
