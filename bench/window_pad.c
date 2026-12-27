// A gamepad for bench/window.sh, preloaded into nfsh: a named pipe standing at
// /dev/input/event99 answers the questions gilrs asks an evdev device, as an Xbox 360 pad.
// What the pipe holds, 24-byte input_events, gilrs reads as a real pad's. This user may
// not make a real virtual device (/dev/uinput is root's).
#define _GNU_SOURCE
#include <dlfcn.h>
#include <linux/input.h>
#include <stdarg.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/stat.h>

static void set(unsigned char *bits, size_t size, unsigned bit) {
	if (bit / 8 < size) bits[bit / 8] |= 1 << bit % 8;
}

int ioctl(int fd, unsigned long request, ...) {
	va_list list;
	va_start(list, request);
	void *to = va_arg(list, void *);
	va_end(list);
	struct stat st;
	if (_IOC_TYPE(request) != 'E' || fstat(fd, &st) || !S_ISFIFO(st.st_mode)) {
		static int (*real)(int, unsigned long, ...);
		if (!real) real = dlsym(RTLD_NEXT, "ioctl");
		return real(fd, request, to);
	}
	static const unsigned short keys[] = {BTN_A, BTN_B, BTN_X, BTN_Y, BTN_TL, BTN_TR,
		BTN_SELECT, BTN_START, BTN_MODE, BTN_THUMBL, BTN_THUMBR};
	static const unsigned short axes[] = {ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ,
		ABS_HAT0X, ABS_HAT0Y};
	unsigned nr = _IOC_NR(request), size = _IOC_SIZE(request);
	if (!(_IOC_DIR(request) & _IOC_READ)) return 0;
	memset(to, 0, size);
	if (nr == _IOC_NR(EVIOCGID)) {
		*(struct input_id *)to = (struct input_id){BUS_USB, 0x045e, 0x028e, 0x0110};
	} else if (nr == _IOC_NR(EVIOCGNAME(0))) {
		strncpy(to, "nfsh's test pad", size - 1);
	} else if (nr == 0x20 + EV_KEY) {
		for (unsigned i = 0; i < sizeof keys / sizeof *keys; i++) set(to, size, keys[i]);
	} else if (nr == 0x20 + EV_ABS) {
		for (unsigned i = 0; i < sizeof axes / sizeof *axes; i++) set(to, size, axes[i]);
	} else if (nr >= 0x40 && nr < 0x40 + ABS_CNT) {
		unsigned axis = nr - 0x40;
		struct input_absinfo *a = to;
		if (axis == ABS_Z || axis == ABS_RZ) a->maximum = 255;
		else if (axis >= ABS_HAT0X) a->minimum = -1, a->maximum = 1;
		else a->minimum = -32768, a->maximum = 32767;
	}
	return size;
}
