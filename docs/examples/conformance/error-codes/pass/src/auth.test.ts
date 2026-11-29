expect(() => { throw new AppError("E_TEST_ONLY"); }).toThrow();
