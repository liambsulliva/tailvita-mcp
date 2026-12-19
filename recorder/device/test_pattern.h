#ifndef RECORDER_TEST_PATTERN_H
#define RECORDER_TEST_PATTERN_H

#define TEST_BITS 20 // the picture number, drawn as black and white cells along the top
#define TEST_CELL_WIDTH 48
#define TEST_CELL_HEIGHT 48
#define TEST_FLASH_PICTURES 120 // a white band and a beep start together this often
#define TEST_FLASH_LENGTH 6

void draw_test_pattern(int seconds);

#endif
